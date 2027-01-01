use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::serve::Listener;
use rustls::ServerConfig;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;
use tokio_util::sync::CancellationToken;

use crate::services::ServerIdentity;

#[derive(Debug, Clone, Copy)]
pub struct TlsLimits {
    pub handshake: Duration,
    pub pending: usize,
}

impl Default for TlsLimits {
    fn default() -> Self {
        Self {
            handshake: Duration::from_secs(10),
            pending: 128,
        }
    }
}

pub fn server_config(identity: &ServerIdentity) -> Result<Arc<ServerConfig>, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(identity.chain.clone(), identity.key.clone_key())?;
    // HTTP/2 would replace the `Host` header that `same_origin` reads.
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

type Accepted = (TlsStream<TcpStream>, SocketAddr);

/// Handshakes run in their own tasks, so an idle client delays nobody.
pub struct TlsListener {
    tcp: TcpListener,
    config: watch::Receiver<Arc<ServerConfig>>,
    limits: TlsLimits,
    handshakes: JoinSet<Option<Accepted>>,
}

impl TlsListener {
    pub fn new(
        tcp: TcpListener,
        config: watch::Receiver<Arc<ServerConfig>>,
        limits: TlsLimits,
    ) -> Self {
        Self {
            tcp,
            config,
            limits,
            handshakes: JoinSet::new(),
        }
    }

    fn start_handshake(&mut self, stream: TcpStream, peer: SocketAddr) {
        // Over the cap the stream is dropped, which closes the connection.
        if self.handshakes.len() >= self.limits.pending {
            tracing::debug!("too many pending tls handshakes");
            return;
        }
        let acceptor = TlsAcceptor::from(self.config.borrow().clone());
        let limit = self.limits.handshake;
        self.handshakes.spawn(async move {
            match tokio::time::timeout(limit, acceptor.accept(stream)).await {
                Ok(Ok(tls)) => return Some((tls, peer)),
                Ok(Err(error)) => tracing::debug!(kind = ?error.kind(), "tls handshake failed"),
                Err(_) => tracing::debug!("tls handshake timed out"),
            }
            None
        });
    }
}

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            tokio::select! {
                // The trait method retries accept errors; tokio's own `accept` does not.
                (stream, peer) = Listener::accept(&mut self.tcp) => {
                    self.start_handshake(stream, peer);
                }
                Some(done) = self.handshakes.join_next() => {
                    if let Ok(Some(accepted)) = done {
                        return accepted;
                    }
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.tcp.local_addr()
    }
}

pub async fn serve_tls(
    listener: TlsListener,
    router: Router,
    shutdown: CancellationToken,
) -> io::Result<()> {
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await
}
