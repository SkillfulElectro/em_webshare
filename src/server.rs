use crate::share::{Draft, Shared};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Multipart, Query, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::Deserialize;
use std::{
    collections::HashMap,
    convert::Infallible,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::io::AsyncWriteExt;
use tower::ServiceExt;
use tower_http::services::ServeFile;

#[derive(Clone)]
struct Api {
    room: Shared,
    password: Arc<str>,
    token: String,
    https: bool,
    pem: Arc<str>,
    failures: Arc<parking_lot::Mutex<HashMap<IpAddr, Instant>>>,
}

#[derive(Default, Deserialize)]
struct Params {
    file: Option<String>,
    #[serde(default)]
    offset: u64,
}

async fn guard(State(api): State<Api>, req: Request, next: Next) -> Response {
    let cookie = req
        .headers()
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let authorized = cookie
        .split(';')
        .any(|pair| pair.trim().strip_prefix("emws=") == Some(api.token.as_str()));
    if !api.password.is_empty() && !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(req).await
}

async fn upload(
    State(api): State<Api>,
    headers: axum::http::HeaderMap,
    mut form: Multipart,
) -> Result<StatusCode, StatusCode> {
    let mut field = form
        .next_field()
        .await
        .map_err(|_| StatusCode::BAD_REQUEST)?
        .ok_or(StatusCode::BAD_REQUEST)?;
    let name = field.file_name().ok_or(StatusCode::BAD_REQUEST)?.to_owned();
    let total = headers
        .get("x-file-size")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or_default();
    let mut progress = crate::share::Incoming::new(api.room.clone(), name.clone(), total);
    let file = api
        .room
        .staging()
        .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    let mut output = tokio::io::BufWriter::with_capacity(
        256 * 1024,
        tokio::fs::File::from_std(
            file.reopen()
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        ),
    );
    while let Some(chunk) = field.chunk().await.map_err(|_| StatusCode::BAD_REQUEST)? {
        output
            .write_all(&chunk)
            .await
            .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
        progress.advance(chunk.len());
    }
    output
        .flush()
        .await
        .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    drop(output);
    api.room
        .publish(&name, file)
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    Ok(StatusCode::CREATED)
}

async fn download(
    State(api): State<Api>,
    Query(params): Query<Params>,
    req: Request,
) -> Result<Response, StatusCode> {
    let name = params.file.ok_or(StatusCode::BAD_REQUEST)?;
    let file = api.room.file(&name).ok_or(StatusCode::NOT_FOUND)?;
    let mut res = ServeFile::new(file.path())
        .oneshot(req)
        .await
        .unwrap()
        .map(Body::new);
    res.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        format!(
            "attachment; filename*=UTF-8''{}",
            utf8_percent_encode(&name, NON_ALPHANUMERIC)
        )
        .parse()
        .map_err(|_| StatusCode::BAD_REQUEST)?,
    );
    Ok(res)
}

async fn events(State(api): State<Api>) -> impl IntoResponse {
    let mut rx = api.room.events.subscribe();
    let stream = async_stream::stream! {
        loop {
            match rx.recv().await {
                Ok((kind, data)) => yield Ok::<_, Infallible>(Event::default().event(kind).data(data)),
                Err(_) => break,
            }
        }
    };
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn login(
    State(api): State<Api>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>,
    Json(password): Json<String>,
) -> Response {
    let now = Instant::now();
    let mut failures = api.failures.lock();
    failures.retain(|_, last| now.duration_since(*last) < Duration::from_secs(3));
    if failures.contains_key(&peer.ip()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if password != api.password.as_ref() {
        failures.insert(peer.ip(), now);
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let secure = if api.https { "; Secure" } else { "" };
    let cookie = format!(
        "emws={}; HttpOnly; SameSite=Strict; Path=/{secure}",
        api.token
    );
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

fn routes(api: Api) -> Router {
    #[derive(Default, Deserialize)]
    struct PageQuery {
        #[serde(default)]
        page: usize,
    }
    let protected = Router::new()
        .route(
            "/api/files",
            get(|State(api): State<Api>| async move { Json(api.room.snapshot()) }),
        )
        .route(
            "/api/files/page",
            get(
                |State(api): State<Api>, Query(query): Query<PageQuery>| async move {
                    Json(api.room.file_page(query.page))
                },
            ),
        )
        .route(
            "/api/upload",
            post(upload).layer(DefaultBodyLimit::disable()),
        )
        .route("/api/download", get(download))
        .route("/api/events", get(events))
        .route(
            "/api/chat",
            post(
                |State(api): State<Api>, Json(draft): Json<Draft>| async move {
                    api.room
                        .post(draft)
                        .map(|_| StatusCode::CREATED)
                        .map_err(|_| StatusCode::BAD_REQUEST)
                },
            )
            .layer(DefaultBodyLimit::max(512 * 1024)),
        )
        .route(
            "/api/chat/history",
            get(
                |State(api): State<Api>, Query(p): Query<Params>| async move {
                    let (total, messages) = api.room.history(p.offset);
                    Json(serde_json::json!({"messages": messages, "total": total}))
                },
            ),
        )
        .route_layer(middleware::from_fn_with_state(api.clone(), guard));
    let mut app = Router::new().merge(protected);
    for (path, mime, text) in [
        (
            "/",
            "text/html; charset=utf-8",
            include_str!("../web/index.html"),
        ),
        (
            "/scripts.js",
            "text/javascript; charset=utf-8",
            include_str!("../web/scripts.js"),
        ),
        ("/styles.css", "text/css", include_str!("../web/styles.css")),
        ("/theme.css", "text/css", include_str!("../web/theme.css")),
        (
            "/sponsor.js",
            "text/javascript; charset=utf-8",
            include_str!("../web/sponsor.js"),
        ),
        (
            "/sponsor-policy",
            "text/plain; charset=utf-8",
            include_str!("../SPONSOR_POLICY.md"),
        ),
    ] {
        app = app.route(
            path,
            get(move || async move { ([(header::CONTENT_TYPE, mime)], text) }),
        );
    }
    app.route("/api/login", post(login).layer(DefaultBodyLimit::max(4096)))
        .route(
            "/sponsor.png",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/png")],
                    include_bytes!("../branding/sponsor.png").as_slice(),
                )
            }),
        )
        .route(
            "/icon.png",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "image/png")],
                    include_bytes!("../branding/emwebshare.png").as_slice(),
                )
            }),
        )
        .route(
            "/cert.crt",
            get(|State(api): State<Api>| async move {
                (
                    [
                        (header::CONTENT_TYPE, "application/x-x509-ca-cert"),
                        (
                            header::CONTENT_DISPOSITION,
                            "attachment; filename=EMWebShare.crt",
                        ),
                    ],
                    api.pem.to_string(),
                )
            }),
        )
        .with_state(api)
}

#[cfg(test)]
#[tokio::test]
async fn file_pages_are_bounded_and_follow_catalog_changes() -> anyhow::Result<()> {
    use axum::body::to_bytes;
    let dir = tempfile::tempdir()?;
    let room = crate::share::Room::new(dir.path())?;
    let app = routes(Api {
        room: room.clone(),
        password: "".into(),
        token: "session".into(),
        https: false,
        pem: "".into(),
        failures: Default::default(),
    });
    let fetch = |path: &'static str| {
        let app = app.clone();
        async move {
            let response = app.oneshot(Request::get(path).body(Body::empty())?).await?;
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = to_bytes(response.into_body(), 64 * 1024).await?;
            Ok::<serde_json::Value, anyhow::Error>(serde_json::from_slice(&bytes)?)
        }
    };
    let empty = fetch("/api/files/page").await?;
    assert_eq!(
        empty,
        serde_json::json!({"total":0,"page":0,"pages":0,"files":[]})
    );
    for i in 0..65 {
        room.publish(&format!("item-{i:02}"), room.staging()?)?;
    }
    let second = fetch("/api/files/page?page=1").await?;
    assert_eq!(second["files"].as_array().unwrap().len(), 32);
    assert_eq!(second["files"][0]["name"], "item-32");
    let all = fetch("/api/files").await?;
    assert_eq!(all.as_array().unwrap().len(), 65);
    assert_eq!(
        fetch("/api/files/page?page=999").await?["files"],
        serde_json::json!([{"name":"item-64","size":0}])
    );
    room.remove("item-64");
    assert_eq!(fetch("/api/files/page?page=2").await?["page"], 1);
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn native_peer_transfers_files_and_chat() -> anyhow::Result<()> {
    use std::io::Write;
    let dir = tempfile::tempdir()?;
    let host = crate::share::Room::new(dir.path())?;
    let local = crate::share::Room::new(dir.path())?;
    let api = Api {
        room: host,
        password: "test".into(),
        token: "session".into(),
        https: false,
        pem: "".into(),
        failures: Default::default(),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = format!("http://{}", listener.local_addr()?);
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            routes(api).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
    });
    let peer = crate::peer::Peer::connect(&address, "test", "", true).await?;
    let mut file = local.staging()?;
    file.write_all(b"binary\0data")?;
    local.publish("sample.dat", file)?;
    peer.upload(local.clone(), "sample.dat").await?;
    assert_eq!(peer.files().await?[0].size, 11);
    local.remove("sample.dat");
    peer.download(local.clone(), "sample.dat").await?;
    assert_eq!(
        std::fs::read(local.file("sample.dat").unwrap().path())?,
        b"binary\0data"
    );
    peer.post("Peer", "hello").await?;
    let history = peer.history(0).await?;
    assert_eq!(history.total, 1);
    assert_eq!(history.messages[0].message, "hello");
    task.abort();
    Ok(())
}

pub struct Running {
    pub urls: Vec<String>,
    pub public_ca: Arc<str>,
    pub ca_fingerprint: String,
    pub handle: axum_server::Handle<SocketAddr>,
    pub task: tokio::task::JoinHandle<std::io::Result<()>>,
}

#[cfg(test)]
#[tokio::test]
async fn secure_peers_require_matching_trust() -> anyhow::Result<()> {
    use crate::peer::Peer;
    let dir = tempfile::tempdir()?;
    let localhost = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let (tls, ca) = crate::tls::prepare(&dir.path().join("host"), &[localhost]).await?;
    let (_, other_ca) = crate::tls::prepare(&dir.path().join("other"), &[localhost]).await?;
    let listener = TcpListener::bind((localhost, 0))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let url = format!("https://{addr}");
    let api = Api {
        room: crate::share::Room::new(dir.path())?,
        password: "pass".into(),
        token: "session".into(),
        https: true,
        pem: ca.clone().into(),
        failures: Default::default(),
    };
    let server = axum_server::from_tcp_rustls(listener, tls)?;
    let task =
        tokio::spawn(server.serve(routes(api).into_make_service_with_connect_info::<SocketAddr>()));
    assert!(Peer::connect(&url, "pass", &other_ca, false).await.is_err());
    assert!(Peer::connect(&url, "pass", "", false).await.is_err());
    assert!(Peer::connect(&format!("http://{addr}"), "pass", &ca, true)
        .await
        .is_err());
    let (first, second) = tokio::try_join!(
        Peer::connect(&url, "pass", &ca, false),
        Peer::connect(&url, "pass", &ca, false)
    )?;
    first.post("first", "encrypted").await?;
    assert_eq!(second.history(0).await?.messages[0].message, "encrypted");
    task.abort();
    Ok(())
}

pub async fn start(
    room: Shared,
    dir: PathBuf,
    port: u16,
    https: bool,
    password: String,
) -> anyhow::Result<Running> {
    #[cfg(all(target_os = "android", feature = "ui"))]
    let addresses: Vec<IpAddr> = crate::android_host::lan_addresses()?
        .into_iter()
        .map(IpAddr::V4)
        .collect();
    #[cfg(not(all(target_os = "android", feature = "ui")))]
    let addresses = crate::lan::addresses();
    listen(
        room,
        dir,
        SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port),
        https,
        password,
        addresses,
        #[cfg(feature = "ui")]
        Some(crate::session::Session::new(true)?),
    )
    .await
}

/// Start from a terminal without relying on a native application context.
pub async fn start_on(
    room: Shared,
    dir: PathBuf,
    bind: SocketAddrV4,
    https: bool,
    password: String,
) -> anyhow::Result<Running> {
    let addresses = if bind.ip().is_unspecified() {
        crate::lan::addresses()
    } else {
        vec![IpAddr::V4(*bind.ip())]
    };
    listen(
        room,
        dir,
        bind,
        https,
        password,
        addresses,
        #[cfg(feature = "ui")]
        None,
    )
    .await
}

async fn listen(
    room: Shared,
    dir: PathBuf,
    bind: SocketAddrV4,
    https: bool,
    password: String,
    mut addresses: Vec<IpAddr>,
    #[cfg(feature = "ui")] foreground: Option<crate::session::Session>,
) -> anyhow::Result<Running> {
    let listener = TcpListener::bind(bind)?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    if addresses.is_empty() {
        addresses.push(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    let (tls, pem) = crate::tls::prepare(&dir, &addresses).await?;
    let ca_fingerprint = crate::tls::fingerprint(&pem)?;
    let public_ca: Arc<str> = pem.into();
    let service = routes(Api {
        room,
        password: password.into(),
        token: uuid::Uuid::new_v4().to_string(),
        https,
        pem: public_ca.clone(),
        failures: Default::default(),
    })
    .into_make_service_with_connect_info::<SocketAddr>();
    let handle = axum_server::Handle::new();
    let control = handle.clone();
    let task = tokio::spawn(async move {
        #[cfg(feature = "ui")]
        let _foreground = foreground;
        if https {
            axum_server::from_tcp_rustls(listener, tls)?
                .handle(control)
                .serve(service)
                .await
        } else {
            axum_server::from_tcp(listener)?
                .handle(control)
                .serve(service)
                .await
        }
    });
    Ok(Running {
        public_ca,
        ca_fingerprint,
        urls: addresses
            .iter()
            .map(|ip| format!("{}://{ip}:{port}", if https { "https" } else { "http" }))
            .collect(),
        handle,
        task,
    })
}
