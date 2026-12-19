mod common;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{TestCloud, call, http, raw_request, spawn_cloud, text_of, try_mcp_client};
use hippocampus::cli::logging::log_filter;
use hippocampus::domain::change::{NodeCreate, PAYLOAD_V};
use hippocampus::domain::{Change, ChangeRecord, Hlc, NodeType, well_formed_device};
use hippocampus::schemas::{ErrorBody, LinkResponse, PushRequest, WIRE_V};
use hippocampus::sync::wire;
use serde_json::json;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tracing::Level;
use tracing_subscriber::layer::SubscriberExt;
use uuid::Uuid;

struct Reply {
    status: u16,
    head: String,
    body: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    }

    fn error(&self) -> ErrorBody {
        serde_json::from_str(&self.body).unwrap()
    }
}

async fn post_link_raw(addr: SocketAddr, body: &str, origin: Option<&str>) -> Reply {
    let origin = origin
        .map(|o| format!("Origin: {o}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "POST /v1/link HTTP/1.1\r\nHost: cloud.test\r\n{origin}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut data = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut data))
        .await
        .unwrap()
        .unwrap();
    let text = String::from_utf8_lossy(&data).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    Reply {
        status,
        head: head.to_owned(),
        body: body.to_owned(),
    }
}

async fn link(addr: SocketAddr, password: &str, name: &str) -> Reply {
    let body = json!({"password": password, "name": name}).to_string();
    post_link_raw(addr, &body, None).await
}

async fn linked(cloud: &TestCloud, name: &str) -> LinkResponse {
    let reply = link(cloud.addr, &cloud.password, name).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    serde_json::from_str(&reply.body).unwrap()
}

async fn mcp(addr: SocketAddr, authorization: Option<&str>) -> Reply {
    let (status, head, body) = raw_request(addr, Some("cloud.test"), None, authorization).await;
    Reply { status, head, body }
}

#[tokio::test]
async fn wrong_password_401() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let reply = link(cloud.addr, "not-the-password", "laptop").await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.error().error, "unauthorized");
    assert!(cloud.auth.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn right_password_200_token_once() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let first = linked(&cloud, "laptop").await;
    let second = linked(&cloud, "phone").await;
    assert!(well_formed_device(&first.token));
    assert_ne!(first.token, second.token);
    assert_ne!(first.token_id, second.token_id);
    let listed = format!("{:?}", cloud.auth.list().await.unwrap());
    assert!(!listed.contains(&first.token));
}

#[tokio::test]
async fn invalid_link_bodies_400() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    for body in [
        "{not json".to_owned(),
        json!({"password": "x"}).to_string(),
        json!({"password": "x", "name": "n", "extra": 1}).to_string(),
        json!({"password": "x", "name": ""}).to_string(),
    ] {
        let reply = post_link_raw(cloud.addr, &body, None).await;
        assert_eq!(reply.status, 400, "{body}");
        assert_eq!(reply.error().error, "invalid");
    }
    let huge = json!({"password": "x".repeat(5000), "name": "n"}).to_string();
    assert_eq!(post_link_raw(cloud.addr, &huge, None).await.status, 413);
}

#[tokio::test]
async fn token_rejections_are_identical_401() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let issued = linked(&cloud, "laptop").await;
    let unknown = format!("Bearer hpd_{}", "0".repeat(64));
    let local = format!("Bearer hpl_{}", "a".repeat(64));
    let revoked = linked(&cloud, "old").await;
    let ok = mcp(cloud.addr, Some(&format!("Bearer {}", revoked.token))).await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    cloud.auth.revoke(revoked.token_id).await.unwrap();
    let revoked = format!("Bearer {}", revoked.token);
    let valid = mcp(cloud.addr, Some(&format!("Bearer {}", issued.token))).await;
    assert_eq!(valid.status, 200);

    let cases = [
        None,
        Some("Bearer hpd_short"),
        Some("Basic abc"),
        Some(unknown.as_str()),
        Some(local.as_str()),
        Some(revoked.as_str()),
    ];
    let mut bodies = Vec::new();
    for authorization in cases {
        let reply = mcp(cloud.addr, authorization).await;
        assert_eq!(reply.status, 401, "{authorization:?}");
        assert_eq!(reply.header("www-authenticate").as_deref(), Some("Bearer"));
        bodies.push(reply.body);
    }
    assert!(bodies.windows(2).all(|w| w[0] == w[1]), "{bodies:?}");
    assert_eq!(
        serde_json::from_str::<ErrorBody>(&bodies[0]).unwrap().error,
        "unauthorized"
    );
}

#[tokio::test]
async fn missing_token_401() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    assert_eq!(mcp(cloud.addr, None).await.status, 401);
    assert!(try_mcp_client(cloud.addr, "anon", None).await.is_err());
}

#[tokio::test]
async fn malformed_token_401() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    for bad in ["Bearer ", "Bearer hpd_", "Bearer hpd_ZZ", "Bearer wrong"] {
        assert_eq!(mcp(cloud.addr, Some(bad)).await.status, 401, "{bad}");
    }
}

#[tokio::test]
async fn local_hpl_token_401() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let token = hippocampus::api::auth::generate_token().unwrap();
    let reply = mcp(cloud.addr, Some(&format!("Bearer {token}"))).await;
    assert_eq!(reply.status, 401);
}

#[tokio::test]
async fn revoked_token_401() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let issued = linked(&cloud, "laptop").await;
    let header = format!("Bearer {}", issued.token);
    assert_eq!(mcp(cloud.addr, Some(&header)).await.status, 200);
    cloud.auth.revoke(issued.token_id).await.unwrap();
    assert_eq!(mcp(cloud.addr, Some(&header)).await.status, 401);
}

#[tokio::test]
async fn link_needs_no_token_mcp_does() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    assert_eq!(
        link(cloud.addr, &cloud.password, "laptop").await.status,
        200
    );
    assert_eq!(mcp(cloud.addr, None).await.status, 401);
}

#[tokio::test]
async fn origin_header_403() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let issued = linked(&cloud, "laptop").await;
    let header = format!("Bearer {}", issued.token);
    let (status, _, _) = raw_request(
        cloud.addr,
        Some("cloud.test"),
        Some("http://evil.test"),
        Some(&header),
    )
    .await;
    assert_eq!(status, 403);
    let body = json!({"password": cloud.password, "name": "x"}).to_string();
    let reply = post_link_raw(cloud.addr, &body, Some("http://evil.test")).await;
    assert_eq!(reply.status, 403);
}

#[tokio::test]
async fn lockout_429_with_retry_after() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    for _ in 0..5 {
        assert_eq!(link(cloud.addr, "wrong", "laptop").await.status, 401);
    }
    let reply = link(cloud.addr, &cloud.password, "laptop").await;
    assert_eq!(reply.status, 429);
    let retry: u64 = reply.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=30).contains(&retry), "{retry}");
    let body = reply.error();
    assert_eq!(body.error, "locked");
    assert_eq!(body.retry_after_secs, Some(retry));
}

#[tokio::test]
async fn mcp_e2e_with_device_token() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let issued = linked(&cloud, "laptop").await;
    let client = try_mcp_client(cloud.addr, "remote", Some(&issued.token))
        .await
        .unwrap();
    let ok = call(
        &client,
        "remember",
        json!({"text": "Kiln firing day at the cloud studio, kilnmarker."}),
    )
    .await;
    assert_eq!(ok.is_error, Some(false), "{}", text_of(&ok));
    let found = text_of(&call(&client, "recall", json!({"query": "kilnmarker"})).await);
    assert!(found.contains("kilnmarker"), "{found}");

    assert_eq!(cloud.storage.device_id(), "cloud");
    let changes = cloud.storage.changes_after(0, 100).await.unwrap();
    assert!(!changes.is_empty());
    assert!(changes.iter().all(|c| c.record.device_id == "cloud"));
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

#[tokio::test]
async fn logs_never_contain_secrets() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    // global: scoped subscribers lose events to callsite caching when sibling tests run in parallel
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let core = cloud.password.replace('-', "");
    assert_eq!(
        link(cloud.addr, "wrong-guess-secret", "laptop")
            .await
            .status,
        401
    );
    let issued = linked(&cloud, "laptop").await;
    let header = format!("Bearer {}", issued.token);
    assert_eq!(mcp(cloud.addr, Some(&header)).await.status, 200);
    assert_eq!(
        mcp(cloud.addr, Some("Bearer hpd_leakcheck")).await.status,
        401
    );
    cloud.auth.revoke(issued.token_id).await.unwrap();
    assert_eq!(mcp(cloud.addr, Some(&header)).await.status, 401);
    let body = json!({"password": cloud.password, "name": "origin-name"}).to_string();
    post_link_raw(cloud.addr, &body, Some("http://evil.test")).await;

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("first boot"), "{logs}");
    assert!(logs.contains("device linked"), "{logs}");
    assert!(logs.contains(&issued.token_id.to_string()), "{logs}");
    for secret in [
        cloud.password.as_str(),
        core.as_str(),
        issued.token.as_str(),
        &issued.token[4..],
        "wrong-guess-secret",
        "hpd_leakcheck",
        "origin-name",
        "evil.test",
    ] {
        assert!(!logs.contains(secret), "leaked {secret}: {logs}");
    }
}

fn alder_push(device: &str) -> String {
    let record = ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: device.to_owned(),
        hlc: Hlc { ms: 10, counter: 0 },
        change: Change::NodeCreate(
            Uuid::from_u128(1),
            NodeCreate {
                v: PAYLOAD_V,
                node_type: NodeType::Theme,
                name: "Alder".into(),
                summary: None,
                created_at: 1,
            },
        ),
    };
    let changes = vec![wire::encode(&record).unwrap()];
    serde_json::to_string(&PushRequest { v: WIRE_V, changes }).unwrap()
}

#[tokio::test]
async fn sync_contact_recorded() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let issued = linked(&cloud, "laptop").await;
    let row = || async {
        let tokens = cloud.store.list_tokens().await.unwrap();
        tokens
            .into_iter()
            .find(|t| t.token_id == issued.token_id)
            .unwrap()
    };
    let fresh = row().await;
    assert_eq!((fresh.last_seen_at, fresh.pull_cursor), (None, None));

    let reply = http(
        cloud.addr,
        "/v1/changes?after=0",
        Some(&issued.token),
        None,
        None,
    )
    .await;
    assert_eq!(reply.status, 200);
    let pulled = row().await;
    assert!(pulled.last_seen_at.is_some());
    assert_eq!(pulled.pull_cursor, Some(0));
    assert_eq!(pulled.device_id, None);

    let body = Some(alder_push("desk"));
    let reply = http(cloud.addr, "/v1/changes", Some(&issued.token), None, body).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let pushed = row().await;
    assert_eq!(pushed.device_id.as_deref(), Some("desk"));
    assert_eq!(pushed.pull_cursor, Some(0));

    let reply = http(
        cloud.addr,
        "/v1/changes?after=1",
        Some(&issued.token),
        None,
        None,
    )
    .await;
    assert_eq!(reply.status, 200);
    let again = row().await;
    assert_eq!(again.pull_cursor, Some(1));
    assert_eq!(again.device_id.as_deref(), Some("desk"));

    let header = format!("Bearer {}", issued.token);
    assert_eq!(mcp(cloud.addr, Some(&header)).await.status, 200);
    assert_eq!(row().await.last_seen_at, again.last_seen_at);

    cloud.auth.revoke(issued.token_id).await.unwrap();
    let reply = http(
        cloud.addr,
        "/v1/changes?after=0",
        Some(&issued.token),
        None,
        None,
    )
    .await;
    assert_eq!(reply.status, 401);
}
