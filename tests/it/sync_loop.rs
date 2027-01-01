use crate::common;
use crate::replica;

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use common::{
    TestCloud, cloud_link, device_token, ms_timing, restart_cloud, spawn_cloud, stop_cloud,
    sync_service_with, wait_until,
};
use hippocampus::domain::TransportError;
use hippocampus::schemas::config::CloudLink;
use hippocampus::schemas::{PushRequest, SyncErrorKind, WIRE_V};
use hippocampus::services::SyncService;
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use hippocampus::sync::client::{SyncClient, SyncError};
use hippocampus::sync::schedule::SyncTiming;
use hippocampus::sync::wire;
use replica::{Replica, dump_path};
use serde_json::json;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct Device {
    r: Replica,
    sync: Arc<SyncService>,
    link: CloudLink,
}

fn device_on(r: Replica, link: CloudLink, client: SyncClient, timing: SyncTiming) -> Device {
    let blobs = BlobStore::beside(&r.path);
    let sync = sync_service_with(r.memory.clone(), r.storage.clone(), client, blobs, timing);
    Device { r, sync, link }
}

async fn join(cloud: &TestCloud, name: &str) -> (Device, Uuid) {
    let (id, token) = device_token(cloud, name).await;
    let link = cloud_link(cloud, id, &token);
    let client = SyncClient::new(&link).unwrap();
    (
        device_on(Replica::open().await, link, client, ms_timing()),
        id,
    )
}

impl Device {
    async fn pending(&self) -> u64 {
        self.r.storage.pending_count().await.unwrap()
    }

    async fn logged(&self) -> usize {
        self.r.log_after(0).await.len()
    }

    fn run(&self, stop: &CancellationToken) -> tokio::task::JoinHandle<()> {
        self.sync.clone().spawn(stop.clone())
    }

    async fn cycle(&self) -> Result<hippocampus::schemas::CycleReport, SyncError> {
        self.sync.run_cycle(&CancellationToken::new()).await
    }
}

async fn note(r: &Replica, name: &str, summary: &str) {
    r.remember(json!({
        "text": format!("{name} came by."),
        "entities": [{"type": "Person", "name": name, "summary": summary}]
    }))
    .await;
}

async fn cloud_logged(cloud: &TestCloud) -> usize {
    cloud.storage.changes_after(0, 100_000).await.unwrap().len()
}

#[tokio::test(flavor = "multi_thread")]
async fn write_on_a_appears_on_b() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let (a, _) = join(&cloud, "laptop").await;
    let (b, _) = join(&cloud, "phone").await;
    let stop = CancellationToken::new();
    let (ha, hb) = (a.run(&stop), b.run(&stop));
    for (name, summary) in [
        ("Ona Reed", "Runs the book club."),
        ("Teo Brandt", "Tea fan."),
    ] {
        note(&a.r, name, summary).await;
    }
    let expected = a.logged().await;
    wait_until("b has a's log", || async { b.logged().await == expected }).await;
    wait_until("a drained", || async { a.pending().await == 0 }).await;
    assert_eq!(a.r.dump().await, b.r.dump().await);
    stop.cancel();
    let _ = tokio::join!(ha, hb);
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_queue_then_recover() {
    let dir = TempDir::new().unwrap();
    let mut cloud = spawn_cloud(dir.path()).await;
    let (a, _) = join(&cloud, "laptop").await;
    stop_cloud(&mut cloud).await;
    note(&a.r, "Ona Reed", "Runs the book club.").await;
    let queued = a.pending().await;
    assert!(queued > 0);
    let stop = CancellationToken::new();
    let handle = a.run(&stop);
    wait_until("failure recorded", || async {
        a.sync.status().await.unwrap().last_error.is_some()
    })
    .await;
    let status = a.sync.status().await.unwrap();
    assert_eq!(status.last_error.unwrap().kind, SyncErrorKind::Unreachable);
    assert_eq!(status.pending, queued);
    restart_cloud(&mut cloud).await;
    wait_until("queue drained", || async { a.pending().await == 0 }).await;
    assert_eq!(cloud_logged(&cloud).await, a.logged().await);
    wait_until("error cleared", || async {
        a.sync.status().await.unwrap().last_error.is_none()
    })
    .await;
    stop.cancel();
    let _ = handle.await;
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_edits_converge_three_stores() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let (a, _) = join(&cloud, "laptop").await;
    let (b, _) = join(&cloud, "phone").await;
    for (r, tag, alias, other) in [
        (&a.r, "A", "Ona", "Rune Aho"),
        (&b.r, "B", "Ona R", "Vera Holt"),
    ] {
        r.remember(json!({
            "text": "Ona Reed joined us for the evening.",
            "entities": [{
                "type": "Person", "name": "Ona Reed", "aliases": [alias],
                "summary": format!("{tag}: runs the book club.")
            }]
        }))
        .await;
        note(r, other, &format!("{tag}: gardener.")).await;
        r.persona(
            "identity",
            &format!("{tag}: identity text."),
            "0000000000000.00000",
        )
        .await;
    }
    for _ in 0..3 {
        a.cycle().await.unwrap();
        b.cycle().await.unwrap();
    }
    let cloud_dump = dump_path(&dir.path().join("h.db")).await;
    assert_eq!(a.r.dump().await, b.r.dump().await);
    assert_eq!(a.r.dump().await, cloud_dump);
    assert_eq!((a.pending().await, b.pending().await), (0, 0));
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn own_changes_return_as_duplicates() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let (a, _) = join(&cloud, "laptop").await;
    note(&a.r, "Ona Reed", "Runs the book club.").await;
    let n = a.logged().await as u32;
    let report = a.cycle().await.unwrap();
    assert_eq!((report.pushed, report.pulled), (n, n));
    assert_eq!((report.applied, report.duplicates), (0, n));
    assert_eq!(a.pending().await, 0);
    assert_eq!(a.r.storage.pull_cursor().await.unwrap(), n as i64);
    cloud.shutdown.cancel();
}

struct Raw {
    addr: SocketAddr,
    accepted: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}

fn status_line(code: u16, extra: &str) -> String {
    format!("HTTP/1.1 {code} X\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n")
}

async fn read_request(stream: &mut TcpStream) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let (head_end, want) = loop {
        let n = stream.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
            let len = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (i + 4, len);
        }
    };
    while buf.len() < head_end + want {
        let n = stream.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

async fn raw_server<F>(delay: Duration, reply: F) -> Raw
where
    F: Fn() -> String + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (accepted, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (seen, top, inflight) = (
        accepted.clone(),
        peak.clone(),
        Arc::new(AtomicUsize::new(0)),
    );
    let reply = Arc::new(reply);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            seen.fetch_add(1, Ordering::SeqCst);
            let (top, inflight, reply) = (top.clone(), inflight.clone(), reply.clone());
            tokio::spawn(async move {
                let now = inflight.fetch_add(1, Ordering::SeqCst) + 1;
                top.fetch_max(now, Ordering::SeqCst);
                read_request(&mut stream).await;
                tokio::time::sleep(delay).await;
                let _ = stream.write_all(reply().as_bytes()).await;
                let _ = stream.shutdown().await;
                inflight.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Raw {
        addr,
        accepted,
        peak,
    }
}

fn fake_link(addr: SocketAddr, host: &str) -> CloudLink {
    CloudLink {
        url: format!("http://{host}:{}", addr.port()),
        token: "hpd_fake".to_owned(),
        token_id: Uuid::from_u128(1),
        authority: None,
    }
}

async fn fake_device(link: CloudLink, client: SyncClient) -> Device {
    device_on(Replica::open().await, link, client, ms_timing())
}

#[tokio::test(flavor = "multi_thread")]
async fn redirect_not_followed() {
    let target = raw_server(Duration::ZERO, || status_line(200, "")).await;
    let location = format!("Location: http://{}/steal\r\n", target.addr);
    let cloud = raw_server(Duration::ZERO, move || status_line(307, &location)).await;
    let link = fake_link(cloud.addr, "127.0.0.1");
    let client = SyncClient::new(&link).unwrap();
    let a = fake_device(link, client).await;
    note(&a.r, "Ona Reed", "Runs the book club.").await;
    let err = a.cycle().await.unwrap_err();
    assert_eq!(err.kind(), SyncErrorKind::Protocol);
    assert_eq!(err.status(), Some(307));
    assert_eq!(cloud.accepted.load(Ordering::SeqCst), 1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(target.accepted.load(Ordering::SeqCst), 0);
    assert!(a.pending().await > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn public_url_refused_every_request() {
    let cloud = raw_server(Duration::ZERO, || status_line(503, "")).await;
    let public = Arc::new(AtomicBool::new(false));
    let flag = public.clone();
    let link = fake_link(cloud.addr, "localhost");
    let client = SyncClient::with_resolver(&link, move |_, _| {
        let ip = if flag.load(Ordering::SeqCst) {
            "8.8.8.8"
        } else {
            "127.0.0.1"
        };
        Ok(vec![ip.parse().unwrap()])
    })
    .unwrap();
    let a = fake_device(link, client).await;
    note(&a.r, "Ona Reed", "Runs the book club.").await;
    let err = a.cycle().await.unwrap_err();
    assert_eq!(err.status(), Some(503));
    let sent = cloud.accepted.load(Ordering::SeqCst);
    assert!(sent >= 1);
    public.store(true, Ordering::SeqCst);
    let err = a.cycle().await.unwrap_err();
    assert!(matches!(
        err,
        SyncError::Transport(TransportError::Public(_))
    ));
    assert_eq!(err.kind(), SyncErrorKind::Transport);
    assert_eq!(cloud.accepted.load(Ordering::SeqCst), sent);
}

#[tokio::test(flavor = "multi_thread")]
async fn revoked_token_halts() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let (a, token_id) = join(&cloud, "laptop").await;
    cloud.auth.revoke(token_id).await.unwrap();
    note(&a.r, "Ona Reed", "Runs the book club.").await;
    let stop = CancellationToken::new();
    let handle = a.run(&stop);
    wait_until("halted", || async { a.sync.status().await.unwrap().halted }).await;
    let first = a.sync.status().await.unwrap().last_error.unwrap();
    assert_eq!(first.kind, SyncErrorKind::Unauthorized);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let later = a.sync.status().await.unwrap();
    assert_eq!(later.last_error.unwrap().at_ms, first.at_ms);
    assert!(later.halted && later.next_attempt_ms.is_none());
    let forced = a.sync.now().await.unwrap();
    assert_eq!(forced.error.unwrap().kind, SyncErrorKind::Unauthorized);
    assert!(forced.status.halted);
    assert!(a.pending().await > 0);
    stop.cancel();
    let _ = handle.await;
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn cycle_is_single_flight() {
    let cloud = raw_server(Duration::from_millis(150), || status_line(503, "")).await;
    let link = fake_link(cloud.addr, "127.0.0.1");
    let client = SyncClient::new(&link).unwrap();
    let a = fake_device(link, client).await;
    let (first, second) = tokio::join!(a.cycle(), a.cycle());
    assert_eq!(first.unwrap_err().status(), Some(503));
    assert_eq!(second.unwrap_err().status(), Some(503));
    assert_eq!(cloud.accepted.load(Ordering::SeqCst), 2);
    assert_eq!(cloud.peak.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn crash_before_mark_pushed_repushes_safely() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let (a, _) = join(&cloud, "laptop").await;
    note(&a.r, "Ona Reed", "Runs the book club.").await;
    let pending = a.r.storage.pending_changes(500).await.unwrap();
    let changes: Vec<_> = pending
        .iter()
        .map(|l| wire::encode(&l.record).unwrap())
        .collect();
    let n = changes.len() as u32;
    let request = Arc::new(PushRequest { v: WIRE_V, changes });
    let client = Arc::new(SyncClient::new(&a.link).unwrap());
    for (applied, duplicates) in [(n, 0), (0, n)] {
        let (client, request) = (client.clone(), request.clone());
        let reply = tokio::task::spawn_blocking(move || client.push(&request))
            .await
            .unwrap()
            .unwrap();
        assert_eq!((reply.applied, reply.duplicates), (applied, duplicates));
    }
    assert_eq!(a.pending().await as u32, n);
    a.cycle().await.unwrap();
    assert_eq!(a.pending().await, 0);
    assert_eq!(cloud_logged(&cloud).await as u32, n);
    let cloud_dump = dump_path(&dir.path().join("h.db")).await;
    assert_eq!(a.r.dump().await, cloud_dump);
    cloud.shutdown.cancel();
}
