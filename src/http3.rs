//! HTTP/3 over QUIC. Every request is handed to the same axum router that serves
//! HTTP/1.1 and HTTP/2, so one set of routes serves every protocol.
use crate::tls::Identity;
use axum::{
    body::Body,
    extract::{ConnectInfo, Request},
};
use futures_util::StreamExt;
use h3::server::RequestStream;
use std::{
    convert::Infallible,
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};
use tokio_util::bytes::{Buf, Bytes};
use tower::Service;

/// HTTP/3 buffers a whole message in `Bytes`, matching the h3 client and the
/// file chunks the rest of the app uses.
type H3Stream = RequestStream<h3_quinn::BidiStream<Bytes>, Bytes>;
type H3Send = RequestStream<h3_quinn::SendStream<Bytes>, Bytes>;
type H3Recv = RequestStream<h3_quinn::RecvStream, Bytes>;

/// A bound QUIC endpoint. Dropping it closes the listener.
#[derive(Clone)]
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
            Arc::new(quinn::TokioRuntime),
        )?;
        Ok(Self { endpoint })
    }

    pub fn local_port(&self) -> Option<u16> {
        self.endpoint.local_addr().ok().map(|a| a.port())
    }

    /// Stops accepting connections and closes the ones already open.
    pub fn close(&self) {
        self.endpoint.close(0u32.into(), b"room stopped");
    }

    fn configure(&self, identity: &Identity) -> io::Result<()> {
        // HTTP/3 requires the `h3` ALPN, which `with_single_cert` does not set.
        let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|_| io::Error::other("QUIC rejected the TLS version policy"))?
        .with_no_client_auth()
        .with_single_cert(identity.chain.clone(), identity.key.clone_key())
        .map_err(|_| io::Error::other("QUIC rejected the host certificate"))?;
        tls.alpn_protocols = vec![b"h3".to_vec()];
        let quic = quinn::crypto::rustls::QuicServerConfig::try_from(tls)
            .map_err(|_| io::Error::other("QUIC needs a TLS 1.3 cipher"))?;
        let mut config = quinn::ServerConfig::with_crypto(Arc::new(quic));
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
            // Keep a handle on the transport so the connection can outlive h3's
            // "no more requests" signal until the peer really closes it.
            let transport = connection.clone();
            let mut h3 = match h3::server::Connection::<_, Bytes>::new(h3_quinn::Connection::new(
                connection,
            ))
            .await
            {
                Ok(h3) => h3,
                Err(_) => return,
            };
            // Each request runs on its own task. h3 ends the accept loop as soon
            // as a request completes while the peer is idle, so the connection
            // stays alive until the peer closes it or the transport fails.
            let mut exchanges = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    accepted = h3.accept() => match accepted {
                        Ok(Some(resolver)) => {
                            let service = service.clone();
                            exchanges.spawn(async move {
                                let _ = exchange(peer, resolver.resolve_request().await, service).await;
                            });
                        }
                        // h3 reports "no more requests" once a request completes
                        // while the peer is idle. The transport stays open so
                        // the client can finish reading, and the peer's close
                        // ends the loop on the next poll.
                        Ok(None) => {
                            let _ = transport.closed().await;
                            break;
                        }
                        Err(_) => break,
                    },
                    _ = exchanges.join_next(), if !exchanges.is_empty() => {}
                }
            }
            while exchanges.join_next().await.is_some() {}
        });
    }
    Ok(())
}

/// Feeds one HTTP/3 request body into an axum `Body`.
struct BodyReader {
    stream: H3Recv,
    finished: bool,
}

impl futures_util::Stream for BodyReader {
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

async fn exchange(
    peer: SocketAddr,
    request: Result<(Request<()>, H3Stream), h3::error::StreamError>,
    mut service: axum::Router,
) -> Result<(), h3::error::StreamError> {
    let (head, stream) = request?;
    // The request body reads from one half; the response writes to the other.
    let (mut send, recv): (H3Send, H3Recv) = stream.split();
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
    let (parts, body) = response.into_parts();
    send.send_response(axum::http::Response::from_parts(parts, ()))
        .await?;
    let mut frames = std::pin::pin!(body.into_data_stream());
    while let Some(frame) = frames.as_mut().next().await {
        match frame {
            Ok(data) => {
                if !data.is_empty() {
                    send.send_data(data).await?;
                }
            }
            Err(_) => {
                send.stop_stream(h3::error::Code::H3_INTERNAL_ERROR);
                return Ok(());
            }
        }
    }
    send.finish().await
}
