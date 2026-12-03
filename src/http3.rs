//! HTTP/3 over QUIC. Every request is handed to the same axum router that serves
//! HTTP/1.1 and HTTP/2, so one set of routes serves every protocol.
use crate::tls::Identity;
use axum::{
    body::Body,
    extract::{ConnectInfo, Request},
};
use bytes::{Buf, Bytes};
use h3::server::RequestStream;
use std::{
    convert::Infallible,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};
use tower::Service;

/// A bound QUIC endpoint. Dropping it closes the listener.
pub struct Endpoint {
    endpoint: quinn::Endpoint,
}

impl Endpoint {
    /// Binds UDP on the same port as the TCP listener.
    pub fn bind(port: u16) -> io::Result<Self> {
        let socket = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port))?;
        socket.set_nonblocking(true)?;
        let endpoint = quinn::Endpoint::new(
            quinn::EndpointConfig::default(),
            None,
            socket,
            Arc::new(quinn::TokioRuntime::new()),
        )?;
        Ok(Self { endpoint })
    }

    pub fn local_port(&self) -> Option<u16> {
        self.endpoint.local_addr().ok().map(|a| a.port())
    }

    fn configure(&self, identity: &Identity) -> io::Result<()> {
        let mut config =
            quinn::ServerConfig::with_single_cert(identity.chain.clone(), identity.key.clone())
                .map_err(|_| io::Error::other("QUIC rejected the host certificate"))?;
        let mut transport = quinn::TransportConfig::default();
        // An idle peer must not keep a connection open forever.
        transport.max_idle_timeout(Some(
            std::time::Duration::from_secs(60)
                .try_into()
                .expect("idle timeout"),
        ));
        // A large window keeps fast LAN transfers from stalling between frames.
        transport.receive_window((16 * 1024 * 1024u32).into());
        config.transport_config(Arc::new(transport));
        self.endpoint.set_server_config(Some(config));
        Ok(())
    }
}

/// Accepts QUIC connections until the endpoint is dropped, running each on its own task.
pub async fn serve(
    endpoint: Endpoint,
    identity: &Identity,
    service: axum::Router,
) -> io::Result<()> {
    endpoint.configure(identity)?;
    let endpoint = Arc::new(endpoint);
    while let Some(incoming) = endpoint.endpoint.accept().await {
        let service = service.clone();
        tokio::spawn(async move {
            let connection = match incoming.await {
                Ok(connection) => connection,
                Err(_) => return,
            };
            let peer = connection.remote_address();
            let mut h3 =
                match h3::server::Connection::new(h3_quinn::Connection::new(connection)).await {
                    Ok(h3) => h3,
                    Err(_) => return,
                };
            while let Ok(Some(resolver)) = h3.accept().await {
                let service = service.clone();
                tokio::spawn(async move {
                    let _ = exchange(peer, resolver.resolve_request().await, service).await;
                });
            }
        });
    }
    Ok(())
}

/// Feeds one HTTP/3 request body into an axum `Body`.
struct BodyReader<S, B> {
    stream: RequestStream<S, B>,
    finished: bool,
}

impl<S, B> futures_util::Stream for BodyReader<S, B>
where
    S: h3::quic::RecvStream,
    B: Buf,
{
    type Item = Result<Bytes, io::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if this.finished {
            return Poll::Ready(None);
        }
        match this.stream.poll_recv_data(cx) {
            Poll::Ready(Ok(Some(mut buf))) => {
                Poll::Ready(Some(Ok(buf.copy_to_bytes(buf.remaining()))))
            }
            Poll::Ready(Ok(None)) => {
                this.finished = true;
                Poll::Ready(None)
            }
            Poll::Ready(Err(_)) => {
                this.finished = true;
                Poll::Ready(Some(Err(io::Error::other("HTTP/3 request stream ended"))))
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

async fn exchange<C, B>(
    peer: SocketAddr,
    request: Result<
        (
            Request<()>,
            RequestStream<<C as h3::quic::Connection<B>>::BidiStream, B>,
        ),
        h3::error::StreamError,
    >,
    mut service: axum::Router,
) -> Result<(), h3::error::StreamError>
where
    C: h3::quic::Connection<B>,
    B: Buf,
{
    let (head, stream) = request?;
    // The request body reads from one half; the response writes to the other.
    let (mut send, recv) = stream.split();
    let (parts, ()) = head.into_parts();
    let reader = BodyReader {
        stream: recv,
        finished: false,
    };
    let mut request = Request::from_parts(parts, Body::from_stream(reader));
    request.extensions_mut().insert(ConnectInfo(peer));
    // A `Router` never fails, so the error type is `Infallible`.
    let response = service
        .call(request)
        .await
        .unwrap_or_else(|never: Infallible| match never {});
    send.send_response(response.map(|_| ())).await?;
    let mut body = std::pin::pin!(response.into_body());
    while let Some(frame) = body.as_mut().frame().await {
        match frame {
            Ok(frame) if frame.is_data() => {
                let Ok(data) = frame.into_data() else {
                    send.stop_stream(h3::error::Code::H3_INTERNAL_ERROR);
                    return Ok(());
                };
                if !data.is_empty() {
                    send.send_data(data).await?;
                }
            }
            Ok(_) => (),
            Err(_) => {
                send.stop_stream(h3::error::Code::H3_INTERNAL_ERROR);
                return Ok(());
            }
        }
    }
    send.finish().await
}
