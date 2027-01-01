mod common;
mod replica;

use std::sync::{Arc, Mutex, OnceLock};

use common::{
    LinkedLocal, cloud_link, device_token, http, spawn_cloud, spawn_linked_local, spawn_service,
    stop_cloud, wait_until,
};
use hippocampus::api::auth::{Access, TokenDigest, generate_token};
use hippocampus::cli::CliError;
use hippocampus::cli::logging::log_filter;
use hippocampus::cli::sync::{
    HALTED, NOT_LINKED, SERVICE_DOWN, SyncCmd, render_not_linked as not_linked_text, render_status,
    run_with,
};
use hippocampus::schemas::config::Config;
use hippocampus::schemas::{
    RecallInput, SyncErrorInfo, SyncErrorKind, SyncNowResponse, SyncStatus,
};
use hippocampus::storage::Storage;
use replica::Replica;
use serde_json::json;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::Level;
use tracing_subscriber::layer::SubscriberExt;

fn note(name: &str, summary: &str) -> serde_json::Value {
    json!({
        "text": format!("{name} came by."),
        "entities": [{"type": "Person", "name": name, "summary": summary}]
    })
}

async fn remember(local: &LinkedLocal, name: &str, summary: &str) {
    let input = serde_json::from_value(note(name, summary)).unwrap();
    local.memory.remember(input, "test").await.unwrap();
}

fn tokened(token: &str) -> impl FnOnce(u16) -> Access {
    let digest = TokenDigest::of(token);
    move |port| Access {
        token: Some(digest),
        ..Access::loopback(port)
    }
}

async fn cli(
    addr: std::net::SocketAddr,
    token: Option<&str>,
    cmd: SyncCmd,
) -> (Result<(), CliError>, String) {
    let mut config = Config::default();
    config.local.addr = addr;
    config.local.token = token.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let result = run_with(&config, cmd, || 0, &mut out);
        (result, String::from_utf8(out).unwrap())
    })
    .await
    .unwrap()
}

async fn raw_get(addr: std::net::SocketAddr, host: &str, path: &str) -> u16 {
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut data = String::new();
    let _ = stream.read_to_string(&mut data).await;
    data.split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn status_reports_pending_cursor_and_error() {
    let dir = TempDir::new().unwrap();
    let cloud_dir = TempDir::new().unwrap();
    let mut cloud = spawn_cloud(cloud_dir.path()).await;
    let (id, token) = device_token(&cloud, "laptop").await;
    let link = cloud_link(&cloud, id, &token);
    stop_cloud(&mut cloud).await;
    let local =
        spawn_linked_local(dir.path(), hippocampus::api::auth::Access::loopback, &link).await;
    remember(&local, "Ona Reed", "Runs the book club.").await;
    let queued = local.storage.pending_count().await.unwrap();
    assert!(queued > 0);

    let addr = local.service.addr;
    let now = http(addr, "/v1/sync/now", None, None, Some(String::new())).await;
    assert_eq!(now.status, 200, "{}", now.body);
    let reply: SyncNowResponse = serde_json::from_str(&now.body).unwrap();
    assert_eq!(reply.error.unwrap().kind, SyncErrorKind::Unreachable);

    let got = http(addr, "/v1/sync/status", None, None, None).await;
    assert_eq!(got.status, 200);
    let status: SyncStatus = serde_json::from_str(&got.body).unwrap();
    assert!(status.linked);
    assert_eq!(status.pending, queued);
    assert_eq!(status.cursor, 0);
    assert_eq!(status.last_error.unwrap().kind, SyncErrorKind::Unreachable);
    assert!(status.next_attempt_ms.is_some());

    let (result, text) = cli(addr, None, SyncCmd::Status).await;
    result.unwrap();
    assert!(text.contains(&format!("pending     {queued}")), "{text}");
    assert!(text.contains("last error  unreachable"), "{text}");
    local.service.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn now_triggers_cycle() {
    let dir = TempDir::new().unwrap();
    let cloud_dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(cloud_dir.path()).await;
    let (id, token) = device_token(&cloud, "laptop").await;
    let link = cloud_link(&cloud, id, &token);
    let local = spawn_linked_local(dir.path(), Access::loopback, &link).await;
    remember(&local, "Ona Reed", "Runs the book club.").await;
    let queued = local.storage.pending_count().await.unwrap();
    assert!(queued > 0);

    let addr = local.service.addr;
    let now = http(addr, "/v1/sync/now", None, None, Some(String::new())).await;
    assert_eq!(now.status, 200, "{}", now.body);
    let reply: SyncNowResponse = serde_json::from_str(&now.body).unwrap();
    assert_eq!(reply.report.unwrap().pushed as u64, queued);
    assert!(reply.error.is_none());
    assert_eq!(reply.status.pending, 0);
    assert!(reply.status.last_success_ms.is_some());
    assert_eq!(local.storage.pending_count().await.unwrap(), 0);
    let on_cloud = cloud.storage.changes_after(0, 100_000).await.unwrap();
    assert_eq!(on_cloud.len() as u64, queued);

    let (result, text) = cli(addr, None, SyncCmd::Now).await;
    result.unwrap();
    assert!(text.starts_with("pushed 0, pulled "), "{text}");
    assert!(text.contains("last error  none"), "{text}");
    local.service.shutdown.cancel();
    cloud.shutdown.cancel();
}

#[tokio::test]
async fn now_not_linked_409() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let now = http(svc.addr, "/v1/sync/now", None, None, Some(String::new())).await;
    assert_eq!(now.status, 409);
    assert_eq!(now.body, r#"{"error":"not_linked"}"#);
    let got = http(svc.addr, "/v1/sync/status", None, None, None).await;
    assert_eq!(got.status, 200);
    let status: SyncStatus = serde_json::from_str(&got.body).unwrap();
    assert!(!status.linked && status.url.is_none() && !status.halted);
    assert_eq!((status.pending, status.cursor), (0, 0));

    for cmd in [SyncCmd::Status, SyncCmd::Now] {
        let (result, _) = cli(svc.addr, None, cmd).await;
        assert!(matches!(result, Err(CliError::Sync(m)) if m == NOT_LINKED));
    }
    svc.shutdown.cancel();
}

#[tokio::test]
async fn status_needs_local_token_when_set() {
    let dir = TempDir::new().unwrap();
    let token = generate_token().unwrap();
    let svc = common::spawn_service_with(dir.path(), tokened(&token)).await;
    for (path, body) in [
        ("/v1/sync/status", None),
        ("/v1/sync/now", Some(String::new())),
    ] {
        let denied = http(svc.addr, path, None, None, body.clone()).await;
        assert_eq!(denied.status, 401, "{path}");
        let wrong = http(svc.addr, path, Some("hpl_wrong"), None, body).await;
        assert_eq!(wrong.status, 401, "{path}");
    }
    let ok = http(svc.addr, "/v1/sync/status", Some(&token), None, None).await;
    assert_eq!(ok.status, 200);
    let (result, _) = cli(svc.addr, None, SyncCmd::Status).await;
    assert!(matches!(result, Err(CliError::Sync(m)) if m.contains("local token")));
    let (result, _) = cli(svc.addr, Some(&token), SyncCmd::Status).await;
    assert!(matches!(result, Err(CliError::Sync(m)) if m == NOT_LINKED));
    svc.shutdown.cancel();
}

#[tokio::test]
async fn status_rejects_foreign_host() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let own = format!("127.0.0.1:{}", svc.port);
    assert_eq!(raw_get(svc.addr, &own, "/v1/sync/status").await, 200);
    assert_eq!(raw_get(svc.addr, "evil.com", "/v1/sync/status").await, 403);
    let origin = http(
        svc.addr,
        "/v1/sync/status",
        None,
        Some("http://evil.com"),
        None,
    )
    .await;
    assert_eq!(origin.status, 403);
    svc.shutdown.cancel();
}

#[test]
fn render_status_lines() {
    let status = SyncStatus {
        linked: true,
        url: Some("http://192.168.1.10:7474".to_owned()),
        pending: 3,
        cursor: 1842,
        last_success_ms: Some(65_000),
        last_error: Some(SyncErrorInfo {
            kind: SyncErrorKind::Unreachable,
            status: Some(503),
            at_ms: 88_000,
        }),
        next_attempt_ms: Some(140_000),
        halted: false,
        blobs_missing: 0,
    };
    let expected = "cloud       http://192.168.1.10:7474\n\
        pending     3\n\
        cursor      1842\n\
        last ok     35 s ago\n\
        last error  unreachable (http 503), 12 s ago\n\
        next try    in 40 s\n";
    assert_eq!(render_status(&status, 100_000), expected);

    let fresh = SyncStatus {
        last_success_ms: None,
        last_error: None,
        next_attempt_ms: None,
        ..status
    };
    let text = render_status(&fresh, 100_000);
    assert!(text.contains("last ok     never\n"), "{text}");
    assert!(text.contains("last error  none\n"), "{text}");
    assert!(text.contains("next try    none\n"), "{text}");
}

#[test]
fn render_not_linked() {
    assert_eq!(
        not_linked_text(),
        "not linked; run: hippocampus cloud link <url>"
    );
    assert_eq!(
        HALTED,
        "the cloud rejected the device token; stop the service and run: hippocampus cloud relink <url>"
    );
}

#[tokio::test]
async fn service_down_message() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    for cmd in [SyncCmd::Status, SyncCmd::Now] {
        let (result, out) = cli(addr, None, cmd).await;
        assert!(matches!(result, Err(CliError::Sync(m)) if m == SERVICE_DOWN));
        assert!(out.is_empty());
    }
    assert_eq!(
        SERVICE_DOWN,
        "service is not running; start it with hippocampus serve or hippocampus service install"
    );
}

#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Buf {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn captured_logs() -> &'static Buf {
    static BUF: OnceLock<Buf> = OnceLock::new();
    BUF.get_or_init(|| {
        let buf = Buf::default();
        let writer = buf.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish()
            .with(log_filter(Level::TRACE));
        let _ = tracing::subscriber::set_global_default(subscriber);
        buf
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn sync_logs_have_ids_and_counts_only() {
    let buf = captured_logs();
    let dir = TempDir::new().unwrap();
    let cloud_dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(cloud_dir.path()).await;
    let (id, token) = device_token(&cloud, "laptop").await;
    let link = cloud_link(&cloud, id, &token);
    let local = spawn_linked_local(dir.path(), Access::loopback, &link).await;
    remember(&local, "Ona Reed", "Runs the book club.").await;
    remember(&local, "Teo Brandt", "Tea fan.").await;
    let reply = local.sync.now().await.unwrap();
    assert!(reply.report.unwrap().pushed > 0);

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("pushed="), "{logs}");
    assert!(logs.contains("pulled="), "{logs}");
    for needle in ["Ona Reed", "Teo Brandt", "book club", "Tea fan", "Bearer"] {
        assert!(!logs.contains(needle), "{needle} leaked: {logs}");
    }
    assert!(!logs.contains(&token), "device token leaked: {logs}");
    assert!(!logs.contains("hpd_"), "token prefix leaked: {logs}");
    local.service.shutdown.cancel();
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn pulled_change_is_recallable() {
    let dir = TempDir::new().unwrap();
    let cloud_dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(cloud_dir.path()).await;
    let (id, token) = device_token(&cloud, "laptop").await;
    let link = cloud_link(&cloud, id, &token);
    let local = spawn_linked_local(dir.path(), Access::loopback, &link).await;

    let (other_id, other_token) = device_token(&cloud, "phone").await;
    let other_link = cloud_link(&cloud, other_id, &other_token);
    let other = Replica::open().await;
    let other_sync = common::sync_service(
        other.memory.clone(),
        other.storage.clone(),
        hippocampus::sync::client::SyncClient::new(&other_link).unwrap(),
        common::ms_timing(),
    );
    other
        .remember(note("Ona Reed", "Runs the book club."))
        .await;
    other_sync
        .run_cycle(&tokio_util::sync::CancellationToken::new())
        .await
        .unwrap();

    let query = || RecallInput {
        query: "Ona Reed".to_owned(),
        focus: vec![],
        max_chars: None,
    };
    let before = serde_json::to_string(&local.recall.recall(query()).await.unwrap()).unwrap();
    assert!(!before.contains("Ona Reed"), "{before}");

    let reply = local.sync.now().await.unwrap();
    assert!(reply.report.unwrap().applied > 0);
    wait_until("recall sees the pulled node", || async {
        let out = local.recall.recall(query()).await.unwrap();
        serde_json::to_string(&out).unwrap().contains("Ona Reed")
    })
    .await;
    local.service.shutdown.cancel();
    cloud.shutdown.cancel();
}
