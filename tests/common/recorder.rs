use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};

use hippocampus::api::tls::server_config;
use hippocampus::services::ServerIdentity;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

const NOT_FOUND: &[u8] =
    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub connections: usize,
    pub first_bytes: Vec<u8>,
    /// Decrypted requests, head and body.
    pub requests: Vec<String>,
}

/// A TLS server that answers 404 to everything and keeps what it receives.
pub struct Recorder {
    pub addr: SocketAddr,
    seen: Arc<Mutex<Seen>>,
    task: JoinHandle<()>,
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Recorder {
    pub async fn spawn(ip: IpAddr, identity: &ServerIdentity) -> Self {
        Self::answering(ip, identity, None).await
    }

    /// Like `spawn`, but `GET /v1/authority` gets this status and body.
    pub async fn offering(ip: IpAddr, identity: &ServerIdentity, status: u16, body: &[u8]) -> Self {
        let head = format!(
            "HTTP/1.1 {status} Answer\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        Self::answering(ip, identity, Some([head.as_bytes(), body].concat())).await
    }

    async fn answering(ip: IpAddr, identity: &ServerIdentity, offer: Option<Vec<u8>>) -> Self {
        let acceptor = TlsAcceptor::from(server_config(identity).unwrap());
        let listener = TcpListener::bind((ip, 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let shared = seen.clone();
        let offer = offer.map(Arc::new);
        let task = tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                tokio::spawn(record(
                    stream,
                    acceptor.clone(),
                    shared.clone(),
                    offer.clone(),
                ));
            }
        });
        Self { addr, seen, task }
    }

    pub fn seen(&self) -> Seen {
        self.seen.lock().unwrap().clone()
    }
}

async fn record(
    stream: TcpStream,
    acceptor: TlsAcceptor,
    seen: Arc<Mutex<Seen>>,
    offer: Option<Arc<Vec<u8>>>,
) {
    let mut first = [0u8];
    let peeked = stream.peek(&mut first).await.unwrap_or(0);
    {
        let mut seen = seen.lock().unwrap();
        seen.connections += 1;
        if peeked == 1 {
            seen.first_bytes.push(first[0]);
        }
    }
    let Ok(mut tls) = acceptor.accept(stream).await else {
        return;
    };
    let Some(request) = read_request(&mut tls).await else {
        return;
    };
    let answer = match &offer {
        Some(offer) if request.starts_with("GET /v1/authority ") => offer.as_slice(),
        _ => NOT_FOUND,
    };
    seen.lock().unwrap().requests.push(request);
    let _ = tls.write_all(answer).await;
    let _ = tls.shutdown().await;
}

async fn read_request(stream: &mut (impl AsyncRead + Unpin)) -> Option<String> {
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        data.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&data);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let head = head.to_ascii_lowercase();
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse::<usize>().ok());
        let complete = match length {
            Some(length) => body.len() >= length,
            None if head.contains("transfer-encoding: chunked") => body.ends_with("0\r\n\r\n"),
            None => true,
        };
        if complete {
            return Some(text.into_owned());
        }
    }
}
