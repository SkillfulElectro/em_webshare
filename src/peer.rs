use crate::share::{transfer_buffer, Entry, History, Shared};
use anyhow::{ensure, Context, Result};
use base64::Engine;
use futures_util::StreamExt;
use reqwest::{header, multipart, Client, Url};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
    DigitallySignedStruct, SignatureScheme,
};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::bytes::{Buf, Bytes};

/// Live progress and cancellation for one upload or download. The UI reads the
/// counters while the network task updates them.
#[derive(Clone)]
pub struct TransferControl {
    loaded: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    cancelled: Arc<AtomicBool>,
    started: Instant,
}

impl TransferControl {
    pub fn new(total: u64) -> Self {
        Self {
            loaded: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(total)),
            cancelled: Arc::new(AtomicBool::new(false)),
            started: Instant::now(),
        }
    }

    pub fn loaded(&self) -> u64 {
        self.loaded.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }

    pub fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
    }

    pub fn set_loaded(&self, loaded: u64) {
        self.loaded.store(loaded, Ordering::Relaxed);
    }

    pub fn speed(&self) -> f64 {
        let elapsed = self.started.elapsed().as_secs_f64();
        if elapsed > 0.15 {
            self.loaded() as f64 / elapsed
        } else {
            0.
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

#[derive(Clone)]
pub struct Peer {
    client: Client,
    origin: Url,
    cookie: header::HeaderValue,
    raw_upload: bool,
    /// A live HTTP/3 connection, used for file transfers because QUIC avoids
    /// TCP's head-of-line blocking on a lossy wireless link. Only HTTPS rooms
    /// offer it, since HTTP/3 is encrypted by design.
    quic: Option<crate::http3::Client>,
}

#[derive(Debug)]
pub struct UnknownIssuer;

impl std::fmt::Display for UnknownIssuer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Host certificate not trusted")
    }
}

/// A first-use probe checks the chain against the root supplied in the
/// handshake. It never sends HTTP or credentials. The resulting root is only
/// used by the normal client after the user approves it for this address.
#[derive(Debug)]
struct FirstUseVerifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for FirstUseVerifier {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        let (root, intermediates) = chain.split_last().ok_or(rustls::Error::InvalidCertificate(
            rustls::CertificateError::UnknownIssuer,
        ))?;
        let mut roots = rustls::RootCertStore::empty();
        roots.add(root.clone())?;
        let verifier = rustls::client::WebPkiServerVerifier::builder_with_provider(
            Arc::new(roots),
            self.provider.clone(),
        )
        .build()
        .map_err(|error| rustls::Error::General(error.to_string()))?;
        verifier.verify_server_cert(leaf, intermediates, name, ocsp, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            signature,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub async fn offered_ca(origin: &Url) -> Result<String> {
    ensure!(
        origin.scheme() == "https",
        "A host certificate requires HTTPS"
    );
    let host = origin.host_str().context("Missing host name")?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let port = origin
        .port_or_known_default()
        .context("Missing HTTPS port")?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(FirstUseVerifier { provider }))
        .with_no_client_auth();
    tokio::time::timeout(Duration::from_secs(8), async {
        let name = ServerName::try_from(host.to_owned())?;
        let stream = tokio::net::TcpStream::connect((host, port)).await?;
        let tls = tokio_rustls::TlsConnector::from(Arc::new(tls))
            .connect(name, stream)
            .await?;
        let root = tls
            .get_ref()
            .1
            .peer_certificates()
            .and_then(|chain| chain.last())
            .context("The host did not offer a certificate")?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(root.as_ref());
        let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");
        for line in encoded.as_bytes().chunks(64) {
            pem.push_str(std::str::from_utf8(line)?);
            pem.push('\n');
        }
        pem.push_str("-----END CERTIFICATE-----\n");
        Ok(pem)
    })
    .await
    .context("Timed out reading the host certificate")?
}

impl std::error::Error for UnknownIssuer {}

fn unknown_issuer(mut error: &(dyn std::error::Error + 'static)) -> bool {
    loop {
        if matches!(
            error.downcast_ref::<rustls::Error>(),
            Some(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer
            ))
        ) {
            return true;
        }
        let next = error
            .downcast_ref::<std::io::Error>()
            .and_then(|error| error.get_ref().map(|inner| inner as &dyn std::error::Error))
            .or_else(|| error.source());
        let Some(next) = next else { return false };
        error = next;
    }
}

/// Reads the address of a room. A host shows a full address, but a bare host
/// and port is also accepted: a missing scheme means plain HTTP, which the
/// caller must still approve. Guessing HTTPS there would fail against a plain
/// room with a protocol error instead of a clear message.
pub(crate) fn parse_address(input: &str) -> Result<Url> {
    let typed = input.trim();
    ensure!(!typed.is_empty(), "Enter the host address and port");
    let with_scheme = if typed.contains("://") {
        typed.to_owned()
    } else {
        format!("http://{typed}")
    };
    let origin = Url::parse(&with_scheme)
        .context("Enter the host address and port, such as http://192.168.1.10:8000")?;
    ensure!(
        matches!(origin.scheme(), "http" | "https")
            && origin.host().is_some()
            && origin.username().is_empty()
            && origin.password().is_none()
            && origin.path() == "/"
            && origin.query().is_none()
            && origin.fragment().is_none(),
        "Enter just the host address and port"
    );
    Ok(origin)
}

impl Peer {
    pub async fn connect(
        address: &str,
        password: &str,
        ca: &str,
        allow_plaintext: bool,
    ) -> Result<Self> {
        let origin = parse_address(address)?;
        let secure = origin.scheme() == "https";
        ensure!(
            secure || allow_plaintext,
            "Plain HTTP requires explicit approval"
        );
        ensure!(
            secure || ca.trim().is_empty(),
            "A trusted certificate requires an HTTPS address"
        );
        let mut builder = Client::builder()
            .https_only(secure)
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none());
        if !ca.trim().is_empty() {
            crate::tls::fingerprint(ca)?;
            builder = builder
                .tls_built_in_root_certs(false)
                .add_root_certificate(reqwest::Certificate::from_pem(ca.as_bytes())?);
        }
        let client = builder.build()?;
        let response = client
            .post(origin.join("api/login")?)
            .json(password)
            .send()
            .await
            .map_err(|error| {
                if unknown_issuer(&error) {
                    anyhow::Error::new(UnknownIssuer)
                } else {
                    error.into()
                }
            })?
            .error_for_status()?;
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .context("Host did not start a session")?
            .to_str()?
            .split(';')
            .next()
            .unwrap_or_default();
        let mut cookie = header::HeaderValue::from_str(cookie)?;
        cookie.set_sensitive(true);
        let raw_upload = response
            .headers()
            .get("x-emws-upload")
            .is_some_and(|v| v == "raw-v1");
        // HTTP/3 needs the QUIC port, which the host names in a header. A peer
        // is not a browser, so it uses HTTP/3 whenever the room is HTTPS, even
        // when browsers are pinned to HTTP/2 or HTTP/1.1.
        let quic_port = response
            .headers()
            .get("x-emws-quic")
            .and_then(|v| v.to_str().ok())
            .and_then(|port| port.parse::<u16>().ok())
            .filter(|&port| origin.port_or_known_default() == Some(port));
        let quic = match quic_port {
            // A failed QUIC handshake leaves the TCP session perfectly usable,
            // so app-to-app traffic falls back instead of failing to connect.
            Some(port) if secure => crate::http3::Client::connect(&origin, ca, port).await.ok(),
            _ => None,
        };
        Ok(Self {
            client,
            cookie,
            origin,
            raw_upload,
            quic,
        })
    }

    pub fn address(&self) -> &str {
        self.origin.as_str().trim_end_matches('/')
    }

    /// The transport used for file transfers, so the screen can show it.
    pub fn transport(&self) -> &'static str {
        match (&self.quic, self.origin.scheme()) {
            (Some(_), _) => "HTTP/3 · QUIC",
            (None, "https") => "HTTPS · TCP",
            _ => "HTTP · TCP",
        }
    }

    pub async fn files(&self) -> Result<Vec<Entry>> {
        Ok(self
            .client
            .get(self.origin.join("api/files")?)
            .header(header::COOKIE, self.cookie.clone())
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
    pub async fn history(&self, offset: u64) -> Result<History> {
        Ok(self
            .client
            .get(self.origin.join("api/chat/history")?)
            .header(header::COOKIE, self.cookie.clone())
            .query(&[("offset", offset)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?)
    }
    pub async fn post(&self, username: &str, message: &str) -> Result<Option<u64>> {
        let response = self
            .client
            .post(self.origin.join("api/chat")?)
            .header(header::COOKIE, self.cookie.clone())
            .json(&serde_json::json!({"username":username,"message":message}))
            .send()
            .await?
            .error_for_status()?;
        // Older hosts acknowledge with the same status but an empty body.
        Ok(response
            .headers()
            .get("x-emwebshare-message-id")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse().ok()))
    }
    pub async fn upload(
        &self,
        source: (std::sync::Arc<crate::share::TemporaryFile>, u64),
        name: &str,
    ) -> Result<()> {
        self.upload_with(source, name, None).await
    }

    pub async fn upload_with(
        &self,
        (source, size): (std::sync::Arc<crate::share::TemporaryFile>, u64),
        name: &str,
        control: Option<TransferControl>,
    ) -> Result<()> {
        if control.as_ref().is_some_and(|control| {
            control.set_total(size);
            control.cancelled()
        }) {
            anyhow::bail!("Upload cancelled");
        }
        if let Some(quic) = &self.quic {
            return self
                .upload_quic(quic, source.reopen()?, name, size, control.as_ref())
                .await;
        }
        let file = tokio::fs::File::from_std(source.reopen()?);
        let capacity = transfer_buffer(Some(size));
        let progress = control.clone();
        let mut sent = 0u64;
        let stream =
            tokio_util::io::ReaderStream::with_capacity(file, capacity).map(move |chunk| {
                if let Some(control) = &progress {
                    if control.cancelled() {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::Interrupted,
                            "Upload cancelled",
                        ));
                    }
                    if let Ok(bytes) = &chunk {
                        sent += bytes.len() as u64;
                        control.set_loaded(sent);
                    }
                }
                chunk
            });
        let body = reqwest::Body::wrap_stream(stream);
        let url = self.origin.join("api/upload")?;
        let request = if self.raw_upload {
            self.client
                .put(url)
                .query(&[("file", name)])
                .header(header::CONTENT_LENGTH, size)
                .body(body)
        } else {
            let part = multipart::Part::stream_with_length(body, size).file_name(name.to_owned());
            self.client
                .post(url)
                .multipart(multipart::Form::new().part("file", part))
        };
        request
            .header(header::COOKIE, self.cookie.clone())
            .header("x-file-size", size)
            .send()
            .await?
            .error_for_status()?;
        if control.as_ref().is_some_and(TransferControl::cancelled) {
            anyhow::bail!("Upload cancelled");
        }
        Ok(())
    }

    pub async fn download(&self, room: Shared, generation: u64, name: &str) -> Result<()> {
        self.download_with(room, generation, name, None).await
    }

    pub async fn download_with(
        &self,
        room: Shared,
        generation: u64,
        name: &str,
        control: Option<TransferControl>,
    ) -> Result<()> {
        if room.generation() != generation {
            return Err(crate::share::SessionChanged.into());
        }
        if control.as_ref().is_some_and(TransferControl::cancelled) {
            anyhow::bail!("Download cancelled");
        }
        if let Some(quic) = &self.quic {
            return self
                .download_quic(quic, room, generation, name, control.as_ref())
                .await;
        }
        let mut response = self
            .client
            .get(self.origin.join("api/download")?)
            .header(header::COOKIE, self.cookie.clone())
            .query(&[("file", name)])
            .send()
            .await?
            .error_for_status()?;
        let total = response.content_length().unwrap_or_default();
        if let Some(control) = &control {
            control.set_total(total);
        }
        let file = room.staging_for(generation)?;
        let mut dest = tokio::io::BufWriter::with_capacity(
            transfer_buffer(Some(total)),
            tokio::fs::File::from_std(file.reopen()?),
        );
        let mut received = 0u64;
        while let Some(chunk) = response.chunk().await? {
            if let Some(control) = &control {
                if control.cancelled() {
                    anyhow::bail!("Download cancelled");
                }
                received += chunk.len() as u64;
                control.set_loaded(received);
            }
            dest.write_all(&chunk).await?;
        }
        if control.as_ref().is_some_and(TransferControl::cancelled) {
            anyhow::bail!("Download cancelled");
        }
        dest.flush().await?;
        drop(dest);
        room.publish_for(generation, name, file)
    }

    /// Uploads over the HTTP/3 connection. The file is read in chunks and
    /// sent as DATA frames as they are read, never buffered whole.
    async fn upload_quic(
        &self,
        quic: &crate::http3::Client,
        source: std::fs::File,
        name: &str,
        size: u64,
        control: Option<&TransferControl>,
    ) -> Result<()> {
        let mut url = self.origin.join("api/upload")?;
        url.query_pairs_mut().append_pair("file", name);
        let request = axum::http::Request::builder()
            .method("PUT")
            .uri(url.as_str())
            .header(header::COOKIE, self.cookie.clone())
            .header("x-file-size", size)
            .header(header::CONTENT_LENGTH, size)
            .body(())?;
        let mut stream = quic.open_stream(request).await?;
        let mut file = tokio::fs::File::from_std(source);
        let capacity = transfer_buffer(Some(size));
        let mut buffer = vec![0u8; capacity];
        let mut sent = 0u64;
        loop {
            if control.is_some_and(TransferControl::cancelled) {
                anyhow::bail!("Upload cancelled");
            }
            let read = file.read(&mut buffer).await?;
            if read == 0 {
                break;
            }
            stream
                .send_data(Bytes::copy_from_slice(&buffer[..read]))
                .await?;
            sent += read as u64;
            if let Some(control) = control {
                control.set_loaded(sent);
            }
        }
        if control.is_some_and(TransferControl::cancelled) {
            anyhow::bail!("Upload cancelled");
        }
        ensure!(sent == size, "The file changed while it was being sent");
        stream.finish().await?;
        let response = stream.recv_response().await?;
        ensure!(
            response.status().is_success(),
            "Upload failed: {}",
            response.status()
        );
        Ok(())
    }

    /// Downloads over the HTTP/3 connection. The body is written to the
    /// staging file as each DATA frame arrives, so a large file never sits in
    /// memory, exactly like the TCP path.
    async fn download_quic(
        &self,
        quic: &crate::http3::Client,
        room: Shared,
        generation: u64,
        name: &str,
        control: Option<&TransferControl>,
    ) -> Result<()> {
        let mut url = self.origin.join("api/download")?;
        url.query_pairs_mut().append_pair("file", name);
        let request = axum::http::Request::builder()
            .method("GET")
            .uri(url.as_str())
            .header(header::COOKIE, self.cookie.clone())
            .body(())?;
        let mut stream = quic.open_stream(request).await?;
        stream.finish().await?;
        let response = stream.recv_response().await?;
        ensure!(
            response.status().is_success(),
            "Download failed: {}",
            response.status()
        );
        let size = response
            .headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok());
        if let Some(control) = control {
            control.set_total(size.unwrap_or_default());
        }
        let file = room.staging_for(generation)?;
        let mut dest = tokio::io::BufWriter::with_capacity(
            transfer_buffer(size),
            tokio::fs::File::from_std(file.reopen()?),
        );
        let mut received = 0u64;
        while let Some(mut chunk) = stream.recv_data().await? {
            if control.is_some_and(TransferControl::cancelled) {
                anyhow::bail!("Download cancelled");
            }
            while chunk.has_remaining() {
                let data = chunk.chunk();
                dest.write_all(data).await?;
                let len = data.len();
                received += len as u64;
                if let Some(control) = control {
                    control.set_loaded(received);
                }
                chunk.advance(len);
            }
        }
        if control.is_some_and(TransferControl::cancelled) {
            anyhow::bail!("Download cancelled");
        }
        ensure!(
            size.is_none_or(|size| size == received),
            "Incomplete HTTP/3 download"
        );
        dest.flush().await?;
        drop(dest);
        room.publish_for(generation, name, file)
    }
}
