use crate::{
    host_settings::Protocol,
    share::{transfer_buffer, Draft, Room, SessionChanged, Shared, TRANSFER_BUFFER},
};
use anyhow::Context;
use axum::{
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Multipart, Query, Request, State},
    http::{header, uri::Authority, HeaderMap, HeaderValue, Method, StatusCode, Version},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Redirect, Response,
    },
    routing::{get, post},
    Extension, Json, Router,
};
use axum_server::{accept::Accept, tls_rustls::RustlsAcceptor};
use futures_util::{future::BoxFuture, Stream, StreamExt};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::Deserialize;
use std::{
    collections::HashMap,
    convert::Infallible,
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_util::either::Either as EitherStream;
use tower::util::Either as EitherService;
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
}

#[derive(Deserialize)]
struct HistoryQuery {
    #[serde(default)]
    offset: u64,
    limit: Option<usize>,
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
    Extension(generation): Extension<RoomGeneration>,
    headers: axum::http::HeaderMap,
    mut form: Multipart,
) -> Result<StatusCode, StatusCode> {
    let field = form
        .next_field()
        .await
        .map_err(|_| StatusCode::BAD_REQUEST)?
        .ok_or(StatusCode::BAD_REQUEST)?;
    let name = field.file_name().ok_or(StatusCode::BAD_REQUEST)?.to_owned();
    let total = headers
        .get("x-file-size")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    store_upload(api.room, generation, &name, total, field).await
}

#[derive(Clone, Copy)]
struct RoomGeneration(u64);

#[derive(Deserialize)]
struct UploadName {
    file: String,
}

#[derive(Deserialize)]
struct UploadCancel {
    id: String,
}

async fn cancel_upload(State(api): State<Api>, Json(request): Json<UploadCancel>) -> StatusCode {
    if api.room.cancel_upload(&request.id) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

async fn upload_raw(
    State(api): State<Api>,
    Extension(generation): Extension<RoomGeneration>,
    Query(query): Query<UploadName>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode, StatusCode> {
    let size: u64 = headers
        .get("x-file-size")
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .ok_or(StatusCode::BAD_REQUEST)?;
    if let Some(length) = headers.get(header::CONTENT_LENGTH) {
        if length.to_str().ok().and_then(|s| s.parse::<u64>().ok()) != Some(size) {
            return Err(StatusCode::BAD_REQUEST);
        }
    }
    store_upload(
        api.room,
        generation,
        &query.file,
        Some(size),
        body.into_data_stream(),
    )
    .await
}

async fn store_upload<E>(
    room: Shared,
    generation: RoomGeneration,
    name: &str,
    size: Option<u64>,
    mut chunks: impl Stream<Item = Result<Bytes, E>> + Unpin,
) -> Result<StatusCode, StatusCode> {
    let name = Room::filename(name).map_err(|_| StatusCode::BAD_REQUEST)?;
    if room.generation() != generation.0 {
        return Err(StatusCode::CONFLICT);
    }
    let mut progress = crate::share::Incoming::new(
        room.clone(),
        generation.0,
        name.to_owned(),
        size.unwrap_or_default(),
    );
    let file = room.staging_for(generation.0).map_err(|error| {
        if error.is::<SessionChanged>() {
            StatusCode::CONFLICT
        } else {
            StatusCode::INSUFFICIENT_STORAGE
        }
    })?;
    let mut output = tokio::io::BufWriter::with_capacity(
        transfer_buffer(size),
        tokio::fs::File::from_std(
            file.reopen()
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        ),
    );
    let mut received = 0u64;
    while let Some(chunk) = chunks.next().await {
        let chunk = chunk.map_err(|_| StatusCode::BAD_REQUEST)?;
        if progress.cancelled() {
            return Err(if room.generation() != generation.0 {
                StatusCode::CONFLICT
            } else {
                StatusCode::REQUEST_TIMEOUT
            });
        }
        received = received
            .checked_add(chunk.len() as u64)
            .ok_or(StatusCode::BAD_REQUEST)?;
        if size.is_some_and(|n| received > n) {
            return Err(StatusCode::BAD_REQUEST);
        }
        output
            .write_all(&chunk)
            .await
            .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
        progress.advance(chunk.len());
    }
    if progress.cancelled() {
        return Err(if room.generation() != generation.0 {
            StatusCode::CONFLICT
        } else {
            StatusCode::REQUEST_TIMEOUT
        });
    }
    if size.is_some_and(|n| received != n) {
        return Err(StatusCode::BAD_REQUEST);
    }
    output
        .flush()
        .await
        .map_err(|_| StatusCode::INSUFFICIENT_STORAGE)?;
    drop(output);
    if progress.cancelled() {
        return Err(if room.generation() != generation.0 {
            StatusCode::CONFLICT
        } else {
            StatusCode::REQUEST_TIMEOUT
        });
    }
    room.publish_for(generation.0, name, file)
        .map_err(|error| {
            if error.is::<SessionChanged>() {
                StatusCode::CONFLICT
            } else {
                StatusCode::INSUFFICIENT_STORAGE
            }
        })?;
    Ok(StatusCode::CREATED)
}

async fn download(
    State(api): State<Api>,
    Query(params): Query<Params>,
    req: Request,
) -> Result<Response, StatusCode> {
    let name = params.file.ok_or(StatusCode::BAD_REQUEST)?;
    serve_download(&api.room, &name, req, TRANSFER_BUFFER).await
}

async fn serve_download(
    room: &Shared,
    name: &str,
    req: Request,
    max_chunk: usize,
) -> Result<Response, StatusCode> {
    let (file, size) = room.file_with_size(name).ok_or(StatusCode::NOT_FOUND)?;
    // Range requests may ask for a few bytes of a very large file.
    let cap = if req.headers().contains_key(header::RANGE) {
        max_chunk.min(64 * 1024)
    } else {
        max_chunk
    };
    // ServeFile only fails for I/O it cannot report through a response, but a
    // panic in a request handler would drop the connection mid-download.
    let mut res = ServeFile::new(file.path())
        .with_buf_chunk_size(transfer_buffer(Some(size)).min(cap))
        .oneshot(req)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Body::new);
    res.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        format!(
            "attachment; filename*=UTF-8''{}",
            utf8_percent_encode(name, NON_ALPHANUMERIC)
        )
        .parse()
        .map_err(|_| StatusCode::BAD_REQUEST)?,
    );
    // The response may outlive a reset. Keep its directory leased
    // until the body is consumed or the client disconnects (also on Windows).
    Ok(res.map(|body| {
        Body::from_stream(async_stream::stream! {
            let _file = file;
            let mut chunks = body.into_data_stream();
            while let Some(chunk) = chunks.next().await {
                yield chunk;
            }
        })
    }))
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
    let mut response = (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response();
    response
        .headers_mut()
        .insert("x-emws-upload", header::HeaderValue::from_static("raw-v1"));
    response
}

fn routes(api: Api) -> Router {
    let generation = RoomGeneration(api.room.generation());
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
            post(upload)
                .put(upload_raw)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/api/upload/cancel",
            post(cancel_upload).layer(DefaultBodyLimit::max(4096)),
        )
        .route("/api/download", get(download))
        .route("/api/events", get(events))
        .route(
            "/api/chat",
            post(
                |State(api): State<Api>,
                 Extension(generation): Extension<RoomGeneration>,
                 Json(draft): Json<Draft>| async move {
                    api.room
                        .post_for(generation.0, draft)
                        .map(|id| {
                            (
                                StatusCode::CREATED,
                                [("x-emwebshare-message-id", id.to_string())],
                            )
                        })
                        .map_err(|error| {
                            if error.is::<SessionChanged>() {
                                StatusCode::CONFLICT
                            } else {
                                StatusCode::BAD_REQUEST
                            }
                        })
                },
            )
            .layer(DefaultBodyLimit::max(512 * 1024)),
        )
        .route(
            "/api/chat/history",
            get(
                |State(api): State<Api>, Query(p): Query<HistoryQuery>| async move {
                    let (total, messages) = api
                        .room
                        .history_limited(p.offset, p.limit.unwrap_or(usize::MAX));
                    Json(crate::share::History { messages, total })
                },
            ),
        )
        .route_layer(middleware::from_fn_with_state(api.clone(), guard))
        .route_layer(Extension(generation));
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
        (
            "/license",
            "text/plain; charset=utf-8",
            include_str!("../LICENSE"),
        ),
    ] {
        app = app.route(
            path,
            get(move || async move {
                // Room pages must match the APIs of the currently running host.
                (
                    [
                        (header::CONTENT_TYPE, mime),
                        (header::CACHE_CONTROL, "no-store"),
                    ],
                    text,
                )
            }),
        );
    }
    app.route("/api/login", post(login).layer(DefaultBodyLimit::max(4096)))
        .route(
            "/source",
            get(|| async { Redirect::temporary(&crate::source_url()) }),
        )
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
                if api.pem.is_empty() {
                    return StatusCode::NOT_FOUND.into_response();
                }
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
                    .into_response()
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
    // Preserve logical UTF-8 through upload, catalog, and download, including
    // decomposed accents and emoji sequences alongside right-to-left text.
    let name = "گزارش 👩🏽‍💻 ภาษาไทย 日本語 e\u{301} + 100%.dat";
    local.publish(name, file)?;
    peer.upload_with(local.file_with_size(name).unwrap(), name, None)
        .await?;
    let files = peer.files().await?;
    assert_eq!((&*files[0].name, files[0].size), (name, 11));
    local.remove(name);
    peer.download_with(local.clone(), local.generation(), name, None)
        .await?;
    assert_eq!(
        std::fs::read(local.file(name).unwrap().path())?,
        b"binary\0data"
    );
    let posted = peer.post("Peer", "hello").await?;
    let history = peer.history(0).await?;
    assert_eq!(history.total, 1);
    assert_eq!(history.messages[0].message, "hello");
    assert_eq!(posted, Some(history.messages[0].id));
    assert!(history.messages[0].sent_at.is_some());
    task.abort();
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn uploads_cannot_finish_in_the_next_room() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let room = Room::new(dir.path())?;
    let router = || {
        routes(Api {
            room: room.clone(),
            password: "".into(),
            token: "session".into(),
            https: false,
            pem: "".into(),
            failures: Default::default(),
        })
    };
    let request = |body| {
        Request::put("/api/upload?file=report.txt")
            .header("x-file-size", 6)
            .body(body)
    };
    let (started, wait_started) = tokio::sync::oneshot::channel();
    let (resume, wait_resume) = tokio::sync::oneshot::channel();
    let data = futures_util::stream::once(async {
        let _ = started.send(());
        Ok::<_, Infallible>(Bytes::from_static(b"old"))
    })
    .chain(futures_util::stream::once(async {
        wait_resume.await.unwrap();
        Ok::<_, Infallible>(Bytes::from_static(b"123"))
    }));
    let old_router = router();
    let upload = tokio::spawn(
        old_router
            .clone()
            .oneshot(request(Body::from_stream(data))?),
    );
    tokio::time::timeout(Duration::from_secs(5), wait_started).await??;
    let old_dirs = std::fs::read_dir(dir.path())?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    assert_eq!(old_dirs.len(), 1);
    room.reset()?;
    assert!(
        old_dirs[0].exists(),
        "the active upload still leases its folder"
    );

    let fresh = router().oneshot(request(Body::from("new123"))?).await?;
    assert_eq!(fresh.status(), StatusCode::CREATED);
    resume.send(()).expect("old upload is waiting for its body");
    assert_eq!(upload.await??.status(), StatusCode::CONFLICT);
    assert!(
        !old_dirs[0].exists(),
        "the rejected upload releases its folder"
    );
    let old_chat = old_router
        .oneshot(
            Request::post("/api/chat")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"username":"Guest","message":"Old chat"}"#))?,
        )
        .await?;
    assert_eq!(old_chat.status(), StatusCode::CONFLICT);
    assert!(room.history(0).1.is_empty());
    assert_eq!(room.snapshot().len(), 1);
    assert_eq!(
        std::fs::read(room.file("report.txt").unwrap().path())?,
        b"new123"
    );
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn download_body_keeps_its_directory_alive_across_reset() -> anyhow::Result<()> {
    use std::io::Write;
    let parent = tempfile::tempdir()?;
    let room = Room::new(parent.path())?;
    let mut file = room.staging()?;
    file.write_all(b"download survives cleanup")?;
    let dir = file.path().parent().unwrap().to_owned();
    room.publish("download.txt", file)?;
    let response = serve_download(
        &room,
        "download.txt",
        Request::get("/").body(Body::empty())?,
        8,
    )
    .await
    .map_err(|status| anyhow::anyhow!("Download failed: {status}"))?;
    room.reset()?;
    assert!(dir.exists());
    let body = axum::body::to_bytes(response.into_body(), 1024).await?;
    assert_eq!(body.as_ref(), b"download survives cleanup");
    assert!(!dir.exists());
    assert!(std::fs::read_dir(parent.path())?.next().is_none());
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn restarting_host_removes_all_previous_private_storage_folders() -> anyhow::Result<()> {
    let parent = tempfile::tempdir()?;
    let selected = tempfile::tempdir()?;
    let room = Room::new(parent.path())?;
    room.publish("original.txt", room.staging()?)?;
    let original_dir = room.storage_path();
    room.set_storage(selected.path())?;
    room.publish("moved.txt", room.staging()?)?;
    room.post(Draft {
        username: "Host".into(),
        message: "previous session".into(),
    })?;

    let (running, task) = start(
        room.clone(),
        parent.path().into(),
        0,
        false,
        String::new(),
        Protocol::Auto,
        false,
    )
    .await?;
    assert!(room.list().is_empty());
    assert!(room.history(0).1.is_empty());
    assert!(!original_dir.exists());
    assert_eq!(room.storage_path(), selected.path());
    // Selected storage keeps real files on disk and clears only the previous
    // session's chat log.
    assert!(!selected.path().join("chat.txt").exists());
    assert_eq!(std::fs::read(selected.path().join("moved.txt"))?, b"");

    room.publish("current.txt", room.staging()?)?;
    let current_file = selected.path().join("current.txt");
    running.shutdown();
    task.await??;
    assert!(
        room.file("current.txt").is_some(),
        "stop preserves the room"
    );
    assert!(current_file.exists());
    drop(running);
    drop(room);
    assert_eq!(std::fs::read(&current_file)?, b"");
    assert!(selected.path().join("moved.txt").exists());
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn cancelling_an_upload_discards_its_staging_file() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let room = Room::new(dir.path())?;
    let app = routes(Api {
        room: room.clone(),
        password: "".into(),
        token: "session".into(),
        https: false,
        pem: "".into(),
        failures: Default::default(),
    });
    let (started, wait_started) = tokio::sync::oneshot::channel();
    let (resume, wait_resume) = tokio::sync::oneshot::channel();
    let data = futures_util::stream::once(async {
        let _ = started.send(());
        Ok::<_, Infallible>(Bytes::from_static(b"half"))
    })
    .chain(futures_util::stream::once(async {
        wait_resume.await.unwrap();
        Ok::<_, Infallible>(Bytes::from_static(b" done"))
    }));
    let upload = tokio::spawn(
        app.clone().oneshot(
            Request::put("/api/upload?file=slow.txt")
                .header("x-file-size", 9)
                .body(Body::from_stream(data))?,
        ),
    );
    tokio::time::timeout(Duration::from_secs(5), wait_started).await??;
    let active = room.uploads();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].filename, "slow.txt");
    let invalid = app
        .clone()
        .oneshot(
            Request::post("/api/upload/cancel")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"id":"not-an-id"}"#))?,
        )
        .await?;
    assert_eq!(invalid.status(), StatusCode::NOT_FOUND);
    let cancel = app
        .clone()
        .oneshot(
            Request::post("/api/upload/cancel")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({"id": active[0].id}).to_string(),
                ))?,
        )
        .await?;
    assert_eq!(cancel.status(), StatusCode::NO_CONTENT);
    assert!(room.uploads().is_empty());
    resume.send(()).expect("upload is waiting for its body");
    assert_eq!(upload.await??.status(), StatusCode::REQUEST_TIMEOUT);
    assert!(room.file("slow.txt").is_none());
    room.reset()?;
    assert!(std::fs::read_dir(dir.path())?.next().is_none());
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn direct_upload_checks_size_before_publishing_and_preserves_ranges() -> anyhow::Result<()> {
    use axum::body::to_bytes;
    let dir = tempfile::tempdir()?;
    let room = Room::new(dir.path())?;
    let app = routes(Api {
        room: room.clone(),
        password: "pass".into(),
        token: "session".into(),
        https: true,
        pem: "".into(),
        failures: Default::default(),
    });
    for (body, expected, authorized, status) in [
        ("one", 3, false, StatusCode::UNAUTHORIZED),
        ("on", 3, true, StatusCode::BAD_REQUEST),
        ("one!", 3, true, StatusCode::BAD_REQUEST),
        ("one", 3, true, StatusCode::CREATED),
    ] {
        let mut request =
            Request::put("/api/upload?file=a%2Bb%20c").header("x-file-size", expected);
        if authorized {
            request = request.header(header::COOKIE, "emws=session");
        }
        let res = app.clone().oneshot(request.body(Body::from(body))?).await?;
        assert_eq!(res.status(), status);
        assert_eq!(room.file("a+b c").is_some(), status == StatusCode::CREATED);
    }
    let request = Request::get("/api/download?file=a%2Bb%20c")
        .header(header::COOKIE, "emws=session")
        .header(header::RANGE, "bytes=1-2")
        .body(Body::empty())?;
    let response = app.clone().oneshot(request).await?;
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 1-2/3");
    assert_eq!(to_bytes(response.into_body(), 2).await?.as_ref(), b"ne");
    let empty = Request::put("/api/upload?file=empty")
        .header(header::COOKIE, "emws=session")
        .header("x-file-size", 0)
        .body(Body::empty())?;
    assert_eq!(app.oneshot(empty).await?.status(), StatusCode::CREATED);
    assert_eq!(room.file_with_size("empty").unwrap().1, 0);
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn browser_download_suggests_the_original_unicode_filename() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let room = Room::new(dir.path())?;
    let app = routes(Api {
        room,
        password: "".into(),
        token: "session".into(),
        https: false,
        pem: "".into(),
        failures: Default::default(),
    });
    let name = "العربية 中文 한국어 Tiếng Việt தமிழ் e\u{301} 👩🏽‍💻 + 50%.txt";
    let encoded = utf8_percent_encode(name, NON_ALPHANUMERIC);
    let request = Request::put(format!("/api/upload?file={encoded}"))
        .header("x-file-size", 4)
        .body(Body::from("data"))?;
    assert_eq!(
        app.clone().oneshot(request).await?.status(),
        StatusCode::CREATED
    );
    let request = Request::get(format!("/api/download?file={encoded}")).body(Body::empty())?;
    let response = app.oneshot(request).await?;
    assert_eq!(response.status(), StatusCode::OK);
    let disposition = response.headers()[header::CONTENT_DISPOSITION].to_str()?;
    let suggested = disposition
        .strip_prefix("attachment; filename*=UTF-8''")
        .unwrap();
    assert_eq!(
        percent_encoding::percent_decode_str(suggested).decode_utf8()?,
        name
    );
    assert_eq!(
        axum::body::to_bytes(response.into_body(), 4)
            .await?
            .as_ref(),
        b"data"
    );
    Ok(())
}

pub struct Running {
    pub urls: Vec<String>,
    pub public_ca: Arc<str>,
    pub handle: axum_server::Handle<SocketAddr>,
    pub protocol: Protocol,
    /// What the listener actually speaks, so the label never claims TLS-only
    /// versions for a plain room.
    https: bool,
    quic: Option<crate::http3::Endpoint>,
    /// Lets nearby devices list this room on their Connect tab.
    pub announce: Option<crate::discovery::Announce>,
}

impl Running {
    /// What this room actually serves, so Auto shows whether QUIC came up.
    pub fn serving_label(&self) -> &'static str {
        if !self.https {
            // Browsers cannot use HTTP/2 or HTTP/3 without TLS, so a plain room
            // is HTTP/1.1 whatever version was selected before.
            return "HTTP/1.1";
        }
        let h3 = self.quic.is_some();
        match (self.protocol, h3) {
            (Protocol::Auto, true) => "Auto · HTTP/3, HTTP/2, HTTP/1.1",
            (Protocol::Auto, false) => "Auto · HTTP/2, HTTP/1.1",
            (Protocol::Http3, _) => "HTTP/3, HTTP/2, HTTP/1.1",
            // A peer is not a browser: it always uses HTTP/3, which is why the
            // QUIC listener is bound even when browsers are pinned to HTTP/2.
            (Protocol::Http2, true) => "HTTP/2 · HTTP/3 for the app",
            (Protocol::Http2, false) => "HTTP/2",
            (Protocol::Http1, true) => "HTTP/1.1 · HTTP/3 for the app",
            (Protocol::Http1, false) => "HTTP/1.1",
        }
    }

    /// Stops both the TCP and QUIC listeners.
    pub fn shutdown(&self) {
        self.handle.shutdown();
        if let Some(endpoint) = &self.quic {
            endpoint.close();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// LAN addresses come from the operating system, or from Android's ConnectivityManager.
/// Android needs its Java runtime, so a failure there is reported before anything binds.
fn lan_addresses() -> anyhow::Result<Vec<IpAddr>> {
    #[cfg(target_os = "android")]
    return Ok(crate::android_host::lan_addresses()?
        .into_iter()
        .map(IpAddr::V4)
        .collect());
    #[cfg(not(target_os = "android"))]
    Ok(crate::lan::addresses())
}

/// Tells clients what the same port speaks besides the TCP response they just
/// got. Browsers only learn about HTTP/3 through `Alt-Svc`, and remembering one
/// for its `ma` lifetime is why a plain room (and an HTTPS room whose selected
/// version is not HTTP/3) sends `clear`: otherwise a browser that saw an older
/// HTTPS room can keep trying an obsolete alternative. Native peers instead
/// read `x-emws-quic`, so app-to-app transfers can use HTTP/3 even when
/// browsers are pinned to another version.
fn with_alt_svc(
    mut response: Response,
    quic_port: Option<u16>,
    https: bool,
    browser_h3: bool,
) -> Response {
    let value = match quic_port {
        Some(port) if browser_h3 => format!("h3=\":{port}\"; ma=3600"),
        _ => "clear".to_owned(),
    };
    if let Ok(value) = value.parse() {
        response.headers_mut().insert(header::ALT_SVC, value);
    }
    if let Some(port) = quic_port {
        if let Ok(value) = HeaderValue::from_str(&port.to_string()) {
            response.headers_mut().insert("x-emws-quic", value);
        }
    }
    // A browser remembers HSTS per host name, not per port, so an HTTPS room
    // on this address would make every later plain-HTTP room upgrade itself to
    // HTTPS and fail. Expiring any stored policy each time keeps HTTP usable.
    if https {
        response.headers_mut().insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=0"),
        );
    }
    response
}

/// Wraps every response so the advertised HTTP/3 port is the one actually bound.
fn advertise_quic(
    quic_port: Option<u16>,
    https: bool,
    browser_h3: bool,
    request: Request,
    next: Next,
) -> impl std::future::Future<Output = Response> + Send {
    async move { with_alt_svc(next.run(request).await, quic_port, https, browser_h3) }
}

#[cfg(test)]
#[test]
fn plain_rooms_clear_alt_svc_and_never_advertise_hsts() {
    // A browser remembers Alt-Svc per host, so a plain room must always clear
    // it; otherwise a remembered h3 advert sends the browser to a TLS port the
    // room does not serve. HSTS is only expired by HTTPS responses.
    let plain = with_alt_svc(Response::new(Body::empty()), None, false, false);
    assert_eq!(plain.headers()[header::ALT_SVC], "clear");
    assert!(plain
        .headers()
        .get(header::STRICT_TRANSPORT_SECURITY)
        .is_none());
    assert!(plain.headers().get("x-emws-quic").is_none());

    let quic = with_alt_svc(Response::new(Body::empty()), Some(8443), true, true);
    assert_eq!(quic.headers()[header::ALT_SVC], "h3=\":8443\"; ma=3600");
    assert_eq!(quic.headers()["x-emws-quic"], "8443");
    assert_eq!(
        quic.headers()[header::STRICT_TRANSPORT_SECURITY],
        "max-age=0"
    );

    // Browsers pinned to HTTP/2 are told nothing about h3, but a peer still
    // finds the QUIC port, so app-to-app transfers stay on HTTP/3.
    let pinned = with_alt_svc(Response::new(Body::empty()), Some(8443), true, false);
    assert_eq!(pinned.headers()[header::ALT_SVC], "clear");
    assert_eq!(pinned.headers()["x-emws-quic"], "8443");
}

#[cfg(test)]
#[tokio::test]
async fn plain_room_has_no_certificate_endpoint() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let app = routes(Api {
        room: crate::share::Room::new(dir.path())?,
        password: "".into(),
        token: "session".into(),
        https: false,
        pem: "".into(),
        failures: Default::default(),
    });
    let response = app
        .oneshot(Request::get("/cert.crt").body(Body::empty())?)
        .await?;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    Ok(())
}

#[cfg(test)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "timed HTTPS loopback comparison on hosted CI"]
async fn transfer_comparison() -> anyhow::Result<()> {
    use std::io::Write;
    let dir = tempfile::tempdir()?;
    let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let identity = crate::tls::prepare(dir.path(), &[ip]).await?;
    let (tls, ca) = (identity.tls.clone(), identity.ca.clone());
    let room = Room::new(dir.path())?;
    let baseline = room.clone();
    let app = routes(Api {
        room: room.clone(),
        password: "".into(),
        token: "benchmark".into(),
        https: true,
        pem: ca.clone().into(),
        failures: Default::default(),
    })
    .route(
        "/baseline",
        get(move |req: Request| async move {
            serve_download(&baseline, "sample", req, 64 * 1024).await
        }),
    );
    let listener = TcpListener::bind((ip, 0))?;
    listener.set_nonblocking(true)?;
    let origin = format!("https://{}", listener.local_addr()?);
    let server = axum_server::from_tcp_rustls(listener, tls)?;
    let task = tokio::spawn(server.serve(app.into_make_service_with_connect_info::<SocketAddr>()));
    let client = reqwest::Client::builder()
        .add_root_certificate(reqwest::Certificate::from_pem(ca.as_bytes())?)
        .timeout(Duration::from_secs(30))
        .build()?;
    let data = Bytes::from(
        (0..16 * 1024 * 1024usize)
            .map(|i| (i.wrapping_mul(31) >> 5) as u8)
            .collect::<Vec<_>>(),
    );
    let mut source = tempfile::NamedTempFile::new_in(dir.path())?;
    source.write_all(&data)?;
    let upload = format!("{origin}/api/upload");
    let mut times: [Vec<f64>; 4] = Default::default();
    for round in 0..4 {
        let order = if round % 2 == 0 {
            [0, 1, 2, 3]
        } else {
            [1, 0, 3, 2]
        };
        for mode in order {
            if mode < 2 {
                room.remove("sample");
            }
            let start = Instant::now();
            let elapsed;
            if mode < 2 {
                let file = tokio::fs::File::from_std(source.reopen()?);
                let capacity = if mode == 0 {
                    128 * 1024
                } else {
                    TRANSFER_BUFFER
                };
                let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::with_capacity(
                    file, capacity,
                ));
                let request = if mode == 0 {
                    let part =
                        reqwest::multipart::Part::stream_with_length(body, data.len() as u64)
                            .file_name("sample");
                    client
                        .post(&upload)
                        .multipart(reqwest::multipart::Form::new().part("file", part))
                } else {
                    client
                        .put(&upload)
                        .query(&[("file", "sample")])
                        .header(header::CONTENT_LENGTH, data.len())
                        .body(body)
                };
                assert_eq!(
                    request
                        .header("x-file-size", data.len())
                        .send()
                        .await?
                        .status(),
                    StatusCode::CREATED
                );
                elapsed = start.elapsed();
                assert!(
                    std::fs::read(room.file("sample").unwrap().path())?.as_slice() == data.as_ref(),
                    "Uploaded contents differ"
                );
            } else {
                let path = if mode == 2 {
                    "/baseline"
                } else {
                    "/api/download?file=sample"
                };
                let mut response = client
                    .get(format!("{origin}{path}"))
                    .send()
                    .await?
                    .error_for_status()?;
                let dest = tempfile::NamedTempFile::new_in(dir.path())?;
                let mut output = tokio::io::BufWriter::with_capacity(
                    TRANSFER_BUFFER,
                    tokio::fs::File::from_std(dest.reopen()?),
                );
                while let Some(chunk) = response.chunk().await? {
                    output.write_all(&chunk).await?;
                }
                output.flush().await?;
                elapsed = start.elapsed();
                assert!(
                    std::fs::read(dest.path())?.as_slice() == data.as_ref(),
                    "Downloaded contents differ"
                );
            }
            if round != 0 {
                times[mode].push(16.0 / elapsed.as_secs_f64());
            }
        }
    }
    for (label, samples) in [
        "multipart upload",
        "raw upload",
        "64 KiB download",
        "256 KiB download",
    ]
    .into_iter()
    .zip(&mut times)
    {
        samples.sort_by(f64::total_cmp);
        println!(
            "HTTPS loopback, 16 MiB, median of 3: {label}: {:.1} MiB/s",
            samples[1]
        );
    }
    task.abort();
    Ok(())
}

#[cfg(test)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http3_serves_the_same_room_as_tcp() -> anyhow::Result<()> {
    use crate::share::Room;
    use tokio_util::bytes::Buf;
    let dir = tempfile::tempdir()?;
    let room = Room::new(dir.path())?;
    room.publish("note.txt", room.staging()?)?;
    let identity = crate::tls::prepare(dir.path(), &[IpAddr::V4(Ipv4Addr::LOCALHOST)]).await?;
    let endpoint = crate::http3::Endpoint::bind(0)?;
    let port = endpoint.local_port().expect("bound UDP port");
    let router = routes(Api {
        room: room.clone(),
        password: "".into(),
        token: "quic".into(),
        https: true,
        pem: identity.ca.clone().into(),
        failures: Default::default(),
    });
    let ca = identity
        .chain
        .last()
        .expect("chain includes the CA")
        .clone();
    let server_endpoint = endpoint.clone();
    endpoint.configure(&identity)?;
    let server = tokio::spawn(crate::http3::serve(endpoint, router));
    // A QUIC client that trusts only the room's own CA.
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca)?;
    let mut client_crypto = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();
    client_crypto.alpn_protocols = vec![b"h3".to_vec()];
    let mut client = quinn::ClientConfig::new(Arc::new(
        quinn::crypto::rustls::QuicClientConfig::try_from(client_crypto)?,
    ));
    client.transport_config(Arc::new(quinn::TransportConfig::default()));
    let socket = std::net::UdpSocket::bind("127.0.0.1:0")?;
    socket.set_nonblocking(true)?;
    let mut client_endpoint = quinn::Endpoint::new(
        quinn::EndpointConfig::default(),
        None,
        socket,
        Arc::new(quinn::TokioRuntime),
    )?;
    client_endpoint.set_default_client_config(client);
    let connection = client_endpoint
        .connect(format!("127.0.0.1:{port}").parse()?, "127.0.0.1")?
        .await?;
    let (mut driver, mut send) =
        h3::client::new(h3_quinn::Connection::new(connection.clone())).await?;
    let request = axum::http::Request::builder()
        .uri("https://127.0.0.1/api/files")
        .body(())?;
    let mut stream = send.send_request(request).await?;
    // Deliver headers before FIN to exercise separate QUIC packet arrival.
    tokio::time::sleep(Duration::from_millis(25)).await;
    stream
        .finish()
        .await
        .context("Finishing the HTTP/3 request")?;
    let response = stream
        .recv_response()
        .await
        .context("Reading the HTTP/3 response")?;
    assert_eq!(response.status(), axum::http::StatusCode::OK);
    let mut body = Vec::new();
    while let Some(mut chunk) = stream.recv_data().await? {
        let len = chunk.remaining();
        body.extend_from_slice(&chunk.copy_to_bytes(len));
    }
    assert_eq!(
        serde_json::from_slice::<Vec<crate::share::Entry>>(&body)?[0].name,
        "note.txt"
    );
    // The response is complete; close the client before stopping the listener.
    connection.close(0u32.into(), b"done");
    let _ = driver.wait_idle().await;
    client_endpoint.wait_idle().await;
    server_endpoint.close();
    let _ = tokio::time::timeout(Duration::from_secs(2), server).await;
    Ok(())
}

#[cfg(test)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_peer_streams_quic_in_tcp_pinned_rooms() -> anyhow::Result<()> {
    tokio::time::timeout(Duration::from_secs(40), async {
        use crate::peer::Peer;
        use std::io::Write;

        let dir = tempfile::tempdir()?;
        let ip = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let identity = crate::tls::prepare(&dir.path().join("host"), &[ip]).await?;
        let other = crate::tls::prepare(&dir.path().join("other"), &[ip]).await?;
        let data: Vec<u8> = (0..1_500_013u32).map(|i| ((i * 33) >> 7) as u8).collect();

        for (protocol, mismatched_quic) in [
            (Protocol::Http1, false),
            (Protocol::Http2, false),
            (Protocol::Http2, true),
        ] {
            let (tcp, endpoint) = bind(0, true, protocol)?;
            let tcp = tcp.context("TCP listener missing")?;
            let endpoint = endpoint.context("QUIC listener missing")?;
            let port = tcp.local_addr()?.port();
            assert_eq!(endpoint.local_port(), Some(port));
            let url = format!("https://{ip}:{port}");
            let room = Room::new(dir.path())?;
            let local = Room::new(dir.path())?;
            let router = routes(Api {
                room: room.clone(),
                password: "pass".into(),
                token: "native-test".into(),
                https: true,
                pem: identity.ca.clone().into(),
                failures: Default::default(),
            })
            .layer(axum::middleware::from_fn(move |request, next| {
                advertise_quic(Some(port), true, false, request, next)
            }));
            let tcp_task = tokio::spawn(serve_tcp(
                tcp,
                tcp_tls(&identity, protocol),
                true,
                protocol,
                router.clone(),
                axum_server::Handle::new(),
            ));
            endpoint.configure(if mismatched_quic { &other } else { &identity })?;
            let udp_task = tokio::spawn(crate::http3::serve(endpoint.clone(), router));

            assert!(Peer::connect(&url, "pass", &other.ca, false).await.is_err());
            let peer = Peer::connect(&url, "pass", &identity.ca, false).await?;
            assert_eq!(
                peer.transport(),
                if mismatched_quic {
                    "HTTPS · TCP"
                } else {
                    "HTTP/3 · QUIC"
                }
            );
            for name in ["first file +.bin", "second #é.bin"] {
                let mut file = local.staging()?;
                file.write_all(&data)?;
                local.publish(name, file)?;
                peer.upload_with(local.file_with_size(name).unwrap(), name, None)
                    .await?;
                assert!(std::fs::read(room.file(name).context("Missing upload")?.path())? == data);
                local.remove(name);
                peer.download_with(local.clone(), local.generation(), name, None)
                    .await?;
                assert!(
                    std::fs::read(local.file(name).context("Missing download")?.path())? == data
                );
            }
            drop(peer);
            endpoint.close();
            udp_task.await??;
            tcp_task.abort();
        }
        anyhow::Ok(())
    })
    .await?
}

#[cfg(test)]
#[tokio::test]
async fn secure_peers_require_matching_trust() -> anyhow::Result<()> {
    use crate::peer::Peer;
    let dir = tempfile::tempdir()?;
    let localhost = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let identity = crate::tls::prepare(&dir.path().join("host"), &[localhost]).await?;
    let (tls, ca) = (identity.tls.clone(), identity.ca.clone());
    let other_ca = crate::tls::prepare(&dir.path().join("other"), &[localhost])
        .await?
        .ca;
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
    assert!(matches!(Peer::connect(&url, "pass", "", false).await,
        Err(error) if error.is::<crate::peer::UnknownIssuer>()));
    let offered = crate::peer::offered_ca(&crate::peer::parse_address(&url)?).await?;
    assert_eq!(
        crate::tls::fingerprint(&offered)?,
        crate::tls::fingerprint(&ca)?
    );
    assert!(Peer::connect(&format!("http://{addr}"), "pass", &ca, true)
        .await
        .is_err());
    let (first, second) = tokio::try_join!(
        Peer::connect(&url, "pass", &offered, false),
        Peer::connect(&url, "pass", &ca, false)
    )?;
    first.post("first", "encrypted").await?;
    assert_eq!(second.history(0).await?.messages[0].message, "encrypted");
    task.abort();
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn failed_host_start_preserves_room() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let room = crate::share::Room::new(dir.path())?;
    room.publish("keep.txt", room.staging()?)?;
    room.post(crate::share::Draft {
        username: "Host".into(),
        message: "Keep this conversation".into(),
    })?;
    let occupied = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    let port = occupied.local_addr()?.port();

    assert!(start(
        room.clone(),
        dir.path().into(),
        port,
        false,
        String::new(),
        Protocol::Auto,
        false
    )
    .await
    .is_err());
    assert!(room.file("keep.txt").is_some());
    assert_eq!(room.history(0).1[0].message, "Keep this conversation");
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn browser_redirects_to_the_room_scheme_on_the_same_port() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let room = Room::new(dir.path())?;
    let path = "/styles.css?theme=dark%20green";
    let mut ca = None;
    // Secure hosting is pinned to h2, but the redirect must still answer
    // plain HTTP/1.1. Test plain hosting both with and without a stored CA.
    for (https, protocol) in [
        (false, Protocol::Auto),
        (true, Protocol::Http2),
        (false, Protocol::Auto),
    ] {
        let (running, task) = start(
            room.clone(),
            dir.path().into(),
            0,
            https,
            "pass".into(),
            protocol,
            false,
        )
        .await?;
        assert!(running.announce.is_none());
        let port = running
            .handle
            .listening()
            .await
            .context("TCP listener missing")?
            .port();
        if https {
            ca = Some(reqwest::Certificate::from_pem(
                running.public_ca.as_bytes(),
            )?);
        } else {
            assert!(running.public_ca.is_empty());
        }
        let (correct, other) = if https {
            ("https", "http")
        } else {
            ("http", "https")
        };
        let url = format!("{correct}://localhost:{port}{path}");
        let wrong_url = format!("{other}://localhost:{port}{path}");
        let builder = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5));
        let client = if let Some(ca) = &ca {
            builder.add_root_certificate(ca.clone()).build()?
        } else {
            assert!(crate::tls::list_cas(dir.path())?.0.is_empty());
            // This first run uses an ephemeral, self-signed certificate.
            builder.danger_accept_invalid_certs(true).build()?
        };
        for method in [Method::GET, Method::HEAD] {
            let response = client.request(method, &wrong_url).send().await?;
            assert_eq!(response.status(), StatusCode::TEMPORARY_REDIRECT);
            assert_eq!(response.headers()[header::LOCATION], url.as_str());
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert!(response.headers().get("x-emws-quic").is_none());
        }
        let wrong_login = format!("{other}://localhost:{port}/api/login");
        let response = client.post(wrong_login).json("pass").send().await?;
        assert_eq!(response.status(), StatusCode::MISDIRECTED_REQUEST);
        assert!(response.headers().get(header::SET_COOKIE).is_none());
        assert!(response.headers().get(header::LOCATION).is_none());

        let response = client.get(url).send().await?;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.version(),
            if https {
                Version::HTTP_2
            } else {
                Version::HTTP_11
            }
        );
        if !https {
            let cert = client
                .get(format!("http://localhost:{port}/cert.crt"))
                .send()
                .await?;
            assert_eq!(cert.status(), StatusCode::NOT_FOUND);
        }
        running.shutdown();
        task.await??;
    }
    Ok(())
}

pub async fn start(
    room: Shared,
    dir: PathBuf,
    port: u16,
    https: bool,
    password: String,
    protocol: Protocol,
    advertise: bool,
) -> anyhow::Result<(Running, tokio::task::JoinHandle<std::io::Result<()>>)> {
    // Serving HTTP/2 or HTTP/3 without TLS gives a listener no browser can
    // speak to, which looks like "the HTTP address does not work". A plain room
    // is HTTP/1.1, and a saved TLS-only choice quietly becomes Auto.
    let protocol = protocol.sanitized(https);
    let addresses = lan_addresses()?;
    let foreground = crate::session::Session::new(true)?;
    let (tcp, quic) = bind(port, https, protocol)?;
    let tcp = tcp.context("TCP listener is missing")?;
    let port = tcp.local_addr()?.port();
    let addresses: Vec<IpAddr> = if addresses.is_empty() {
        vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]
    } else {
        addresses
    };
    let identity = if https {
        Some(crate::tls::prepare(&dir, &addresses).await?)
    } else {
        None
    };
    let tls = match &identity {
        Some(identity) => tcp_tls(identity, protocol),
        None => crate::tls::redirect_tls(&dir, &addresses).await?,
    };
    let public_ca: Arc<str> = identity
        .as_ref()
        .map(|identity| identity.ca.clone())
        .unwrap_or_default()
        .into();
    let quic_port = quic.as_ref().and_then(|endpoint| endpoint.local_port());
    if let Some(endpoint) = &quic {
        endpoint.configure(
            identity
                .as_ref()
                .context("HTTP/3 requires a host identity")?,
        )?;
    }
    // Browsers are only pointed at HTTP/3 when the selected version includes
    // it; a peer finds the port through `x-emws-quic` in every HTTPS room.
    let browser_h3 = protocol.quic();
    // Keep the current files and chat intact if preparing the new host fails.
    // Reset before starting either listener so peers only see the new session.
    room.reset()?;
    let router = routes(Api {
        room,
        password: password.into(),
        token: uuid::Uuid::new_v4().to_string(),
        https,
        pem: public_ca.clone(),
        failures: Default::default(),
    })
    .layer(axum::middleware::from_fn(move |request, next| {
        advertise_quic(quic_port, https, browser_h3, request, next)
    }));
    let handle = axum_server::Handle::new();
    let control = handle.clone();
    let tcp_router = router.clone();
    let quic_server = quic.clone();
    let task = tokio::spawn(async move {
        let _foreground = foreground;
        let tcp_fut = serve_tcp(tcp, tls, https, protocol, tcp_router, control);
        if let Some(endpoint) = quic_server {
            tokio::select! {
                result = tcp_fut => result,
                result = crate::http3::serve(endpoint, router) => result,
            }
        } else {
            tcp_fut.await
        }
    });
    // Advertise each physical LAN interface rather than just the first address.
    let announce = advertise
        .then(|| {
            crate::discovery::Announce::start(
                &crate::discovery::device_name(),
                port,
                https,
                quic.is_some(),
            )
            .ok()
        })
        .flatten();
    Ok((
        Running {
            public_ca,
            urls: addresses
                .iter()
                .map(|ip| format!("{}://{ip}:{port}", if https { "https" } else { "http" }))
                .collect(),
            handle,
            protocol,
            https,
            quic,
            announce,
        },
        task,
    ))
}

/// TCP and QUIC share the certificate, but only the selected HTTP versions are
/// advertised through ALPN. HTTP/3 itself is discovered via `Alt-Svc`.
fn tcp_tls(
    identity: &crate::tls::Identity,
    protocol: Protocol,
) -> axum_server::tls_rustls::RustlsConfig {
    let mut config = (*identity.tls.get_inner()).clone();
    config.alpn_protocols = match protocol {
        Protocol::Auto => vec![b"h2".to_vec(), b"http/1.1".to_vec()],
        Protocol::Http1 => vec![b"http/1.1".to_vec()],
        Protocol::Http2 => vec![b"h2".to_vec()],
        // HTTP/3 rooms still bootstrap over TCP; QUIC is discovered via Alt-Svc.
        Protocol::Http3 => vec![b"h2".to_vec(), b"http/1.1".to_vec()],
    };
    axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(config))
}

#[derive(Clone)]
struct SchemeAcceptor {
    tls: RustlsAcceptor,
    https: bool,
    redirect: Router,
}

impl<S: Send + 'static> Accept<TcpStream, S> for SchemeAcceptor {
    type Stream = EitherStream<TcpStream, tokio_rustls::server::TlsStream<TcpStream>>;
    type Service = EitherService<S, Router>;
    type Future = BoxFuture<'static, io::Result<(Self::Stream, Self::Service)>>;

    fn accept(&self, stream: TcpStream, room: S) -> Self::Future {
        let acceptor = self.clone();
        Box::pin(async move {
            // A TLS ClientHello starts with a handshake record (0x16), while
            // HTTP starts with a method. Peek without consuming either one.
            let mut first = [0];
            let n =
                tokio::time::timeout(Duration::from_secs(10), stream.peek(&mut first)).await??;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let encrypted = first[0] == 0x16;
            let stream = if encrypted {
                EitherStream::Right(acceptor.tls.accept(stream, ()).await?.0)
            } else {
                EitherStream::Left(stream)
            };
            let service = if acceptor.https == encrypted {
                EitherService::Left(room)
            } else {
                EitherService::Right(acceptor.redirect)
            };
            Ok((stream, service))
        })
    }
}

fn redirect_scheme(request: Request, port: u16, https: bool) -> Response {
    let uri = request.uri();
    let authority = uri.authority().cloned().or_else(|| {
        request
            .headers()
            .get(header::HOST)?
            .to_str()
            .ok()?
            .parse::<Authority>()
            .ok()
    });
    let Some(authority) = authority else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let host = authority.host();
    // Use the authority the client addressed, with this listener's port.
    // Reject user info and host characters a browser could reinterpret.
    if authority.as_str().contains('@')
        || host.is_empty()
        || !(host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
            || host
                .strip_prefix('[')
                .and_then(|host| host.strip_suffix(']'))
                .is_some_and(|host| host.parse::<std::net::Ipv6Addr>().is_ok()))
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Some(path) = uri
        .path_and_query()
        .map(|path| path.as_str())
        .filter(|path| path.starts_with('/'))
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let target = format!(
        "{}://{host}:{port}{path}",
        if https { "https" } else { "http" }
    );
    let mut response = if matches!(*request.method(), Method::GET | Method::HEAD) {
        Redirect::temporary(&target).into_response()
    } else {
        // Do not replay a login, upload or another write across schemes.
        (
            StatusCode::MISDIRECTED_REQUEST,
            "Use the room's displayed address for this request",
        )
            .into_response()
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    with_alt_svc(response, None, !https, false)
}

async fn serve_tcp(
    listener: TcpListener,
    tls: axum_server::tls_rustls::RustlsConfig,
    https: bool,
    protocol: Protocol,
    room: Router,
    control: axum_server::Handle<SocketAddr>,
) -> io::Result<()> {
    let port = listener.local_addr()?.port();
    let redirect =
        Router::new().fallback(move |request| async move { redirect_scheme(request, port, https) });
    let room = room.layer(middleware::from_fn(
        move |request: Request, next: Next| async move {
            let matches_version = match protocol {
                Protocol::Http1 => matches!(request.version(), Version::HTTP_10 | Version::HTTP_11),
                Protocol::Http2 => request.version() == Version::HTTP_2,
                Protocol::Auto | Protocol::Http3 => true,
            };
            if matches_version {
                next.run(request).await
            } else {
                StatusCode::HTTP_VERSION_NOT_SUPPORTED.into_response()
            }
        },
    ));
    // Auto connection detection lets an HTTP/1.1 browser get the redirect
    // even when the actual HTTPS room requires HTTP/2.
    axum_server::from_tcp(listener)?
        .acceptor(SchemeAcceptor {
            tls: RustlsAcceptor::new(tls),
            https,
            redirect,
        })
        .handle(control)
        .serve(room.into_make_service_with_connect_info::<SocketAddr>())
        .await
}

/// Binds only the transports the selected protocol needs. In Auto mode a UDP
/// failure is not fatal, so the room still serves HTTP/2 and HTTP/1.1.
fn bind(
    port: u16,
    https: bool,
    protocol: Protocol,
) -> anyhow::Result<(Option<TcpListener>, Option<crate::http3::Endpoint>)> {
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port))?;
    listener.set_nonblocking(true)?;
    let port = listener.local_addr()?.port();
    // Every HTTPS room binds QUIC, even when browsers are pinned to HTTP/2 or
    // HTTP/1.1: an EMWebShare peer is not a browser, it speaks HTTP/3 directly,
    // so app-to-app transfers can prefer QUIC. Only an explicit
    // HTTP/3 room treats a UDP bind failure as fatal; the others keep serving
    // their HTTP version over TCP.
    let quic = if https {
        match crate::http3::Endpoint::bind(port) {
            Ok(endpoint) => Some(endpoint),
            Err(error) if protocol == Protocol::Http3 => return Err(error.into()),
            Err(_) => None,
        }
    } else {
        None
    };
    Ok((Some(listener), quic))
}
