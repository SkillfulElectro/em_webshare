use crate::share::{Entry, Message, Shared};
use anyhow::{ensure, Context, Result};
use reqwest::{header, multipart, Client, Url};
use serde::Deserialize;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

#[derive(Clone)]
pub struct Peer {
    client: Client,
    origin: Url,
    cookie: header::HeaderValue,
}

#[derive(Deserialize)]
pub struct History {
    pub messages: Vec<Message>,
    pub total: u64,
}

impl Peer {
    pub async fn connect(
        address: &str,
        password: &str,
        ca: &str,
        allow_plaintext: bool,
    ) -> Result<Self> {
        let origin =
            Url::parse(address.trim()).context("Enter the full HTTP or HTTPS host address")?;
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
            .await?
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
        Ok(Self {
            client,
            cookie,
            origin,
        })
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
        let source = room.file(name).context("Local file was removed")?;
        let file = tokio::fs::File::from_std(source.reopen()?);
        let size = file.metadata().await?.len();
        let capacity = size.clamp(1, 128 * 1024) as usize;
        let stream = tokio_util::io::ReaderStream::with_capacity(file, capacity);
        let body = reqwest::Body::wrap_stream(stream);
        let part = multipart::Part::stream_with_length(body, size).file_name(name.to_owned());
        self.client
            .post(self.origin.join("api/upload")?)
            .header(header::COOKIE, self.cookie.clone())
            .header("x-file-size", size)
            .multipart(multipart::Form::new().part("file", part))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
    pub async fn download(&self, room: Shared, name: &str) -> Result<()> {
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
            256 * 1024,
            tokio::fs::File::from_std(file.reopen()?),
        );
        while let Some(chunk) = response.chunk().await? {
            dest.write_all(&chunk).await?;
        }
        dest.flush().await?;
        drop(dest);
        room.publish(name, file)
    }
}
