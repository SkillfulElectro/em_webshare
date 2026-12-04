use crate::share::{transfer_buffer, Entry, Message, Shared};
use anyhow::{ensure, Context, Result};
use reqwest::{header, multipart, Client, Url};
use serde::Deserialize;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::bytes::{Buf, Bytes};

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

#[derive(Deserialize)]
pub struct History {
    pub messages: Vec<Message>,
    pub total: u64,
}

#[derive(Debug)]
pub struct UnknownIssuer;

impl std::fmt::Display for UnknownIssuer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "Host certificate not trusted. Paste the host’s public CA certificate and try again.",
        )
    }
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
    pub async fn post(&self, username: &str, message: &str) -> Result<()> {
        self.client
            .post(self.origin.join("api/chat")?)
            .header(header::COOKIE, self.cookie.clone())
            .json(&serde_json::json!({"username":username,"message":message}))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
    pub async fn upload(&self, room: Shared, name: &str) -> Result<()> {
        let (source, size) = room
            .file_with_size(name)
            .context("Local file was removed")?;
        if let Some(quic) = &self.quic {
            return self.upload_quic(quic, source.reopen()?, name, size).await;
        }
        let file = tokio::fs::File::from_std(source.reopen()?);
        let capacity = transfer_buffer(Some(size));
        let stream = tokio_util::io::ReaderStream::with_capacity(file, capacity);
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
        Ok(())
    }
    pub async fn download(&self, room: Shared, name: &str) -> Result<()> {
        if let Some(quic) = &self.quic {
            return self.download_quic(quic, room, name).await;
        }
        let mut response = self
            .client
            .get(self.origin.join("api/download")?)
            .header(header::COOKIE, self.cookie.clone())
            .query(&[("file", name)])
            .send()
            .await?
            .error_for_status()?;
        let file = room.staging()?;
        let mut dest = tokio::io::BufWriter::with_capacity(
            transfer_buffer(response.content_length()),
            tokio::fs::File::from_std(file.reopen()?),
        );
        while let Some(chunk) = response.chunk().await? {
            dest.write_all(&chunk).await?;
        }
        dest.flush().await?;
        drop(dest);
        room.publish(name, file)
    }

    /// Uploads over the HTTP/3 connection. The file is read in chunks and
    /// sent as DATA frames as they are read, never buffered whole.
    async fn upload_quic(
        &self,
        quic: &crate::http3::Client,
        source: std::fs::File,
        name: &str,
        size: u64,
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
            let read = file.read(&mut buffer).await?;
            if read == 0 {
                break;
            }
            stream
                .send_data(Bytes::copy_from_slice(&buffer[..read]))
                .await?;
            sent += read as u64;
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
        name: &str,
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
        let file = room.staging()?;
        let mut dest = tokio::io::BufWriter::with_capacity(
            transfer_buffer(size),
            tokio::fs::File::from_std(file.reopen()?),
        );
        let mut received = 0u64;
        while let Some(mut chunk) = stream.recv_data().await? {
            while chunk.has_remaining() {
                let data = chunk.chunk();
                dest.write_all(data).await?;
                let len = data.len();
                received += len as u64;
                chunk.advance(len);
            }
        }
        ensure!(
            size.is_none_or(|size| size == received),
            "Incomplete HTTP/3 download"
        );
        dest.flush().await?;
        drop(dest);
        room.publish(name, file)
    }
}
