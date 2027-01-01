#![cfg(unix)]

use std::io;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::routing::{get, post};
use hippocampus::api::tls::{TlsLimits, TlsListener, serve_tls, server_config};
use hippocampus::cli::cloud_tls::{CloudTls, TlsSettings};
use hippocampus::services::CertificateAuthority;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore, ServerConfig};
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_util::sync::CancellationToken;

use crate::common::tls::{certificate, hosts};

const LONG: Duration = Duration::from_secs(30);

fn authority(dir: &Path, names: &[&str]) -> CertificateAuthority {
    CertificateAuthority::open(dir, &hosts(names), OffsetDateTime::now_utc()).unwrap()
}

struct Server {
    addr: SocketAddr,
    root: CertificateDer<'static>,
    config: watch::Sender<Arc<ServerConfig>>,
    handled: Arc<AtomicUsize>,
    shutdown: CancellationToken,
    join: JoinHandle<io::Result<()>>,
    dir: tempfile::TempDir,
}

impl Server {
    async fn start(handshake: Duration, pending: usize) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let first = authority(dir.path(), &["cloud.lan"]);
        let (config, receiver) = watch::channel(server_config(first.identity()).unwrap());
        let tcp = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .await
            .unwrap();
        let addr = tcp.local_addr().unwrap();
        let handled = Arc::new(AtomicUsize::new(0));
        let count = handled.clone();
        let hit = move || {
            count.fetch_add(1, Ordering::SeqCst);
            std::future::ready("ok")
        };
        let router = Router::new()
            .route("/", get(hit.clone()))
            .route("/v1/link", post(hit));
        let shutdown = CancellationToken::new();
        let limits = TlsLimits { handshake, pending };
        let listener = TlsListener::new(tcp, receiver, limits);
        let join = tokio::spawn(serve_tls(listener, router, shutdown.clone()));
        Self {
            addr,
            root: certificate(&dir.path().join("tls/root.crt")),
            config,
            handled,
            shutdown,
            join,
            dir,
        }
    }

    async fn silent(&self) -> TcpStream {
        TcpStream::connect(self.addr).await.unwrap()
    }

    fn client(&self, alpn: &[&str]) -> TlsConnector {
        let mut roots = RootCertStore::empty();
        roots.add(self.root.clone()).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.alpn_protocols = alpn.iter().map(|p| p.as_bytes().to_vec()).collect();
        TlsConnector::from(Arc::new(config))
    }

    async fn connect(&self, client: &TlsConnector) -> io::Result<TlsStream<TcpStream>> {
        let name = ServerName::try_from("cloud.lan").unwrap();
        client.connect(name, self.silent().await).await
    }

    async fn good_request(&self) {
        let mut stream = self.connect(&self.client(&[])).await.unwrap();
        exchange(&mut stream).await;
    }
}

/// One request on a connection that stays open.
async fn exchange(stream: &mut TlsStream<TcpStream>) {
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: cloud.lan\r\n\r\n")
        .await
        .unwrap();
    let mut answer = Vec::new();
    while !answer.ends_with(b"\r\n\r\nok") {
        let mut chunk = [0; 512];
        let read = stream.read(&mut chunk).await.unwrap();
        assert!(read > 0, "closed early");
        answer.extend_from_slice(&chunk[..read]);
    }
    assert!(answer.starts_with(b"HTTP/1.1 200"));
}

/// Everything the server sends until it closes; panics if it stays open.
async fn until_closed(stream: &mut TcpStream) -> Vec<u8> {
    let mut received = Vec::new();
    // A reset also counts as closed.
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut received))
        .await
        .expect("connection left open");
    received
}

#[tokio::test]
async fn silent_connections_delay_nobody_and_are_closed() {
    let server = Server::start(Duration::from_secs(2), 128).await;
    let mut idle = Vec::new();
    for _ in 0..20 {
        idle.push(server.silent().await);
    }
    let start = Instant::now();
    server.good_request().await;
    assert!(start.elapsed() < Duration::from_secs(1));
    for stream in &mut idle {
        assert!(until_closed(stream).await.is_empty());
    }
}

#[tokio::test]
async fn over_the_cap_a_new_connection_is_closed() {
    let server = Server::start(LONG, 2).await;
    let first = server.silent().await;
    let _second = server.silent().await;
    assert!(until_closed(&mut server.silent().await).await.is_empty());
    drop(first);
    // The freed slot is seen once the listener has joined the failed handshake.
    tokio::time::sleep(Duration::from_millis(200)).await;
    server.good_request().await;
}

#[tokio::test]
async fn broken_handshakes_do_not_stop_the_server() {
    let server = Server::start(LONG, 128).await;
    let mut garbage = server.silent().await;
    garbage.write_all(&[0xff; 64]).await.unwrap();
    until_closed(&mut garbage).await;
    let mut half = server.silent().await;
    half.write_all(&[0x16, 0x03, 0x01, 0x02, 0x00, 0x01])
        .await
        .unwrap();
    half.shutdown().await.unwrap();
    until_closed(&mut half).await;
    let reset = server.silent().await;
    reset.set_zero_linger().unwrap();
    drop(reset);
    server.good_request().await;
}

#[tokio::test]
async fn plain_http_gets_no_http_answer() {
    let server = Server::start(LONG, 128).await;
    for request in [
        "GET / HTTP/1.1\r\nHost: cloud.lan\r\n\r\n",
        "POST /v1/link HTTP/1.1\r\nHost: cloud.lan\r\nContent-Length: 2\r\n\r\n{}",
    ] {
        let mut stream = server.silent().await;
        stream.write_all(request.as_bytes()).await.unwrap();
        let answer = until_closed(&mut stream).await;
        assert!(!answer.windows(5).any(|w| w == b"HTTP/"));
    }
    assert_eq!(server.handled.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn only_http_1_1_is_negotiated() {
    let server = Server::start(LONG, 128).await;
    let client = server.client(&["h2", "http/1.1"]);
    let stream = server.connect(&client).await.unwrap();
    assert_eq!(stream.get_ref().1.alpn_protocol(), Some(&b"http/1.1"[..]));
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn failed_handshakes_log_only_at_debug_without_peer_data() {
    // With one scoped subscriber, a callsite first hit by a parallel test is cached as off.
    // A second registered one makes tracing ask all of them.
    let _second = tracing::Dispatch::new(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(io::sink)
            .finish(),
    );
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let server = Server::start(LONG, 128).await;
    log.0.lock().unwrap().clear();
    for _ in 0..10 {
        let mut stream = server.silent().await;
        stream.shutdown().await.unwrap();
        until_closed(&mut stream).await;
    }
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let ours: Vec<&str> = text.lines().filter(|l| l.contains("hippocampus")).collect();
    assert!(!ours.is_empty(), "nothing captured");
    assert!(ours.iter().all(|l| l.contains("DEBUG")), "{text}");
    assert!(!text.contains("127.0.0.1"), "{text}");
    for level in [" INFO ", " WARN ", " ERROR "] {
        assert!(!text.contains(level), "{text}");
    }
}

#[tokio::test]
async fn a_swap_keeps_open_streams_and_serves_new_ones_the_new_certificate() {
    let server = Server::start(LONG, 128).await;
    let client = server.client(&[]);
    let peer =
        |stream: &TlsStream<TcpStream>| stream.get_ref().1.peer_certificates().unwrap()[0].clone();
    let mut old = server.connect(&client).await.unwrap();
    exchange(&mut old).await;

    let next = authority(server.dir.path(), &["cloud.lan", "192.168.1.2"]);
    server
        .config
        .send_replace(server_config(next.identity()).unwrap());
    exchange(&mut old).await;
    let mut new = server.connect(&client).await.unwrap();
    exchange(&mut new).await;
    assert_ne!(peer(&old), peer(&new));
    assert_eq!(peer(&new), next.identity().chain[0]);
}

#[tokio::test]
async fn shutdown_does_not_wait_for_a_pending_handshake() {
    let server = Server::start(LONG, 128).await;
    let mut idle = server.silent().await;
    server.good_request().await;
    server.shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(2), server.join)
        .await
        .expect("shutdown waited")
        .unwrap()
        .unwrap();
    assert!(until_closed(&mut idle).await.is_empty());
}

fn cloud_tls(dir: &Path, now: OffsetDateTime) -> CloudTls {
    let settings = TlsSettings {
        hosts: hosts(&["cloud.lan"]),
    };
    CloudTls::open(dir, &settings, now).unwrap()
}

fn served(config: &watch::Receiver<Arc<ServerConfig>>) -> *const ServerConfig {
    Arc::as_ptr(&config.borrow())
}

#[test]
fn a_renewal_reaches_a_receiver_subscribed_afterwards() {
    let dir = tempfile::tempdir().unwrap();
    let now = OffsetDateTime::now_utc();
    let mut tls = cloud_tls(dir.path(), now);
    let file = dir.path().join("tls/server.pem");
    // The receiver is dropped at once, so nothing is subscribed during the check.
    let first = served(&tls.config());
    let before = certificate(&file);
    tls.check(now);
    assert_eq!(served(&tls.config()), first);
    tls.check(now + time::Duration::days(380));
    assert_ne!(certificate(&file), before);
    assert_ne!(served(&tls.config()), first);
}

#[tokio::test]
async fn the_spawned_check_renews_and_stops_on_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let now = OffsetDateTime::now_utc();
    drop(cloud_tls(dir.path(), now));
    // Reopened far ahead, the certificate is not valid yet by the real clock.
    let tls = cloud_tls(dir.path(), now + time::Duration::days(400));
    let mut receiver = tls.config();
    let shutdown = CancellationToken::new();
    let task = tls.spawn(Duration::from_millis(20), shutdown.clone());
    tokio::time::timeout(Duration::from_secs(5), receiver.changed())
        .await
        .expect("no renewal")
        .unwrap();
    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("task still running")
        .unwrap();
}
