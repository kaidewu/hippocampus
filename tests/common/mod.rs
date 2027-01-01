#![allow(dead_code)]

pub mod certs;
pub mod engines;
pub mod recorder;
pub mod tls;
pub mod web;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hippocampus::api;
use hippocampus::api::LocalSync;
use hippocampus::api::auth::Access;
use hippocampus::api::web::WebAssets;
use hippocampus::cli::config::ConfigFile;
use hippocampus::cli::serve::boot_auth;
use hippocampus::domain::change::{AttachmentAdd, BlobCreate, PAYLOAD_V};
use hippocampus::domain::{
    AdminPassword, AttachmentOwner, Change, ChangeRecord, Hlc, Stamp, blob_id, text_hash,
};
use hippocampus::schemas::config::CloudLink;
use hippocampus::services::{
    AuthService, CaptureService, MemoryService, RecallService, SemanticService, SettingsService,
    SyncService, spool_dir,
};
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::sqlite::{Role, SqliteStorage};
use hippocampus::storage::{CloudAuthStore, NewAttachment, NewBlob, Storage};
use hippocampus::sync::client::SyncClient;
use hippocampus::sync::schedule::SyncTiming;
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation,
};
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{RoleClient, ServiceExt};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

#[derive(rust_embed::RustEmbed)]
#[folder = "tests/fixtures/web-dist/"]
struct FixtureDist;

pub type McpClient = RunningService<RoleClient, ClientConfig>;

pub struct TestService {
    pub addr: SocketAddr,
    pub port: u16,
    pub shutdown: CancellationToken,
    pub join: JoinHandle<std::io::Result<()>>,
}

pub async fn spawn_service(dir: &Path) -> TestService {
    spawn_service_with(dir, Access::loopback).await
}

pub async fn spawn_service_with(dir: &Path, access: impl FnOnce(u16) -> Access) -> TestService {
    let storage = Arc::new(SqliteStorage::open(&dir.join("h.db")).await.unwrap());
    let semantic = Arc::new(SemanticService::off());
    let memory = Arc::new(
        MemoryService::open(storage.clone(), semantic.clone())
            .await
            .unwrap()
            .with_blobs(BlobStore::beside(&dir.join("h.db"))),
    );
    let recall = Arc::new(
        RecallService::open(storage.clone(), semantic)
            .await
            .unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shutdown = CancellationToken::new();
    let sync = LocalSync {
        service: None,
        storage,
    };
    let capture = Arc::new(CaptureService::new(
        memory.clone(),
        spool_dir(&dir.join("h.db")),
    ));
    let startup = capture.clone();
    tokio::spawn(async move {
        startup.drain().await;
    });
    let router = api::router(
        memory,
        recall,
        capture,
        access(addr.port()),
        sync,
        settings(dir),
        &shutdown,
    );
    let join = tokio::spawn(api::serve(listener, router, shutdown.clone()));
    TestService {
        addr,
        port: addr.port(),
        shutdown,
        join,
    }
}

fn settings(dir: &Path) -> Arc<SettingsService> {
    Arc::new(SettingsService::new(
        ConfigFile::at(dir.join("config.json")),
        None,
    ))
}

pub struct LinkedLocal {
    pub service: TestService,
    pub memory: Arc<MemoryService>,
    pub recall: Arc<RecallService>,
    pub storage: Arc<SqliteStorage>,
    pub sync: Arc<SyncService>,
}

pub async fn spawn_linked_local(
    dir: &Path,
    access: impl FnOnce(u16) -> Access,
    link: &CloudLink,
) -> LinkedLocal {
    let storage = Arc::new(SqliteStorage::open(&dir.join("h.db")).await.unwrap());
    let semantic = Arc::new(SemanticService::off());
    let memory = Arc::new(
        MemoryService::open(storage.clone(), semantic.clone())
            .await
            .unwrap()
            .with_blobs(BlobStore::beside(&dir.join("h.db"))),
    );
    let recall = Arc::new(
        RecallService::open(storage.clone(), semantic)
            .await
            .unwrap(),
    );
    let sync = sync_service_with(
        memory.clone(),
        storage.clone(),
        SyncClient::new(link).unwrap(),
        BlobStore::beside(&dir.join("h.db")),
        ms_timing(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shutdown = CancellationToken::new();
    let local = LocalSync {
        service: Some(sync.clone()),
        storage: storage.clone(),
    };
    let capture = Arc::new(CaptureService::new(
        memory.clone(),
        spool_dir(&dir.join("h.db")),
    ));
    let router = api::router(
        memory.clone(),
        recall.clone(),
        capture,
        access(addr.port()),
        local,
        settings(dir),
        &shutdown,
    );
    let join = tokio::spawn(api::serve(listener, router, shutdown.clone()));
    LinkedLocal {
        service: TestService {
            addr,
            port: addr.port(),
            shutdown,
            join,
        },
        memory,
        recall,
        storage,
        sync,
    }
}

pub struct TestCloud {
    pub addr: SocketAddr,
    pub shutdown: CancellationToken,
    pub join: JoinHandle<std::io::Result<()>>,
    pub storage: Arc<dyn Storage>,
    pub store: Arc<dyn CloudAuthStore>,
    pub auth: Arc<AuthService>,
    pub password: String,
    pub dir: PathBuf,
}

pub async fn spawn_cloud(dir: &Path) -> TestCloud {
    let storage = SqliteStorage::open_with(&dir.join("h.db"), Role::Cloud)
        .await
        .unwrap();
    spawn_cloud_with(Arc::new(storage), dir, None).await
}

#[allow(dead_code)]
pub async fn spawn_cloud_seeded(dir: &Path, seed: &str) -> TestCloud {
    let storage = SqliteStorage::open_with(&dir.join("h.db"), Role::Cloud)
        .await
        .unwrap();
    let seed = AdminPassword::parse(seed).unwrap();
    spawn_cloud_with(Arc::new(storage), dir, Some(seed)).await
}

pub async fn spawn_cloud_on(engine: &impl engines::Engine, dir: &Path) -> TestCloud {
    spawn_cloud_with(engine.open_cloud().await, dir, None).await
}

async fn spawn_cloud_with(
    storage: Arc<dyn engines::StorageAll>,
    dir: &Path,
    seed: Option<AdminPassword>,
) -> TestCloud {
    let store: Arc<dyn CloudAuthStore> = storage.clone();
    let storage: Arc<dyn Storage> = storage;
    let mut banner = Vec::new();
    let auth = boot_auth(&store, dir, seed.as_ref(), &mut banner)
        .await
        .unwrap();
    let password = match &seed {
        Some(seed) => seed.core().to_owned(),
        None => String::from_utf8(banner)
            .unwrap()
            .lines()
            .nth(1)
            .unwrap()
            .to_owned(),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (shutdown, join) = serve_cloud(&storage, &auth, dir, listener).await;
    TestCloud {
        addr,
        shutdown,
        join,
        storage,
        store,
        auth,
        password,
        dir: dir.to_owned(),
    }
}

async fn serve_cloud(
    storage: &Arc<dyn Storage>,
    auth: &Arc<AuthService>,
    dir: &Path,
    listener: TcpListener,
) -> (CancellationToken, JoinHandle<std::io::Result<()>>) {
    let semantic = Arc::new(SemanticService::off());
    let memory = Arc::new(
        MemoryService::open(storage.clone(), semantic.clone())
            .await
            .unwrap()
            .with_blobs(BlobStore::beside(&dir.join("h.db"))),
    );
    let recall = Arc::new(
        RecallService::open(storage.clone(), semantic)
            .await
            .unwrap(),
    );
    let shutdown = CancellationToken::new();
    let router = api::cloud_router(
        memory,
        recall,
        auth.clone(),
        storage.clone(),
        BlobStore::beside(&dir.join("h.db")),
        WebAssets::new(FixtureDist::get),
        &shutdown,
    );
    let join = tokio::spawn(api::serve(listener, router, shutdown.clone()));
    (shutdown, join)
}

pub async fn stop_cloud(cloud: &mut TestCloud) {
    cloud.shutdown.cancel();
    let _ = (&mut cloud.join).await;
}

pub async fn restart_cloud(cloud: &mut TestCloud) {
    let listener = loop {
        match TcpListener::bind(cloud.addr).await {
            Ok(listener) => break listener,
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    };
    let (shutdown, join) = serve_cloud(&cloud.storage, &cloud.auth, &cloud.dir, listener).await;
    cloud.shutdown = shutdown;
    cloud.join = join;
}

#[allow(unused_macros)]
macro_rules! both_clouds {
    ($body:ident, $sqlite:ident, $pg:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            use $crate::common::engines::SqliteEngine;
            let engine = SqliteEngine(tempfile::tempdir().unwrap());
            let dir = tempfile::tempdir().unwrap();
            $body($crate::common::spawn_cloud_on(&engine, dir.path()).await).await;
        }

        #[tokio::test]
        #[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
        async fn $pg() {
            use $crate::common::engines::PgEngine;
            let Some(engine) = PgEngine::create().await else {
                return;
            };
            let dir = tempfile::tempdir().unwrap();
            $body($crate::common::spawn_cloud_on(&engine, dir.path()).await).await;
        }
    };
}

#[allow(unused_imports)]
pub(crate) use both_clouds;

pub fn cloud_link(cloud: &TestCloud, token_id: uuid::Uuid, token: &str) -> CloudLink {
    CloudLink {
        url: format!("http://{}", cloud.addr),
        token: token.to_owned(),
        token_id,
        authority: None,
    }
}

pub fn ms_timing() -> SyncTiming {
    let ms = Duration::from_millis;
    SyncTiming {
        debounce: ms(20),
        max_delay: ms(200),
        pull_every: ms(100),
        backoff_base: ms(20),
        backoff_cap: ms(80),
        poll: ms(10),
    }
}

pub fn sync_service(
    memory: Arc<MemoryService>,
    storage: Arc<SqliteStorage>,
    client: SyncClient,
    timing: SyncTiming,
) -> Arc<SyncService> {
    let blobs =
        BlobStore::new(std::env::temp_dir().join(format!("hpc-blobs-{}", uuid::Uuid::now_v7())));
    sync_service_with(memory, storage, client, blobs, timing)
}

pub fn sync_service_with(
    memory: Arc<MemoryService>,
    storage: Arc<SqliteStorage>,
    client: SyncClient,
    blobs: BlobStore,
    timing: SyncTiming,
) -> Arc<SyncService> {
    Arc::new(SyncService::new(
        memory,
        storage,
        Arc::new(client),
        blobs,
        timing,
    ))
}

pub async fn wait_until<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !check().await {
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub async fn device_token(cloud: &TestCloud, name: &str) -> (uuid::Uuid, String) {
    let issued = cloud.auth.link(&cloud.password, name).await.unwrap();
    (issued.token_id, issued.token.expose().to_owned())
}

pub struct Http {
    pub status: u16,
    pub body: String,
}

pub async fn http(
    addr: SocketAddr,
    path: &str,
    token: Option<&str>,
    origin: Option<&str>,
    body: Option<String>,
) -> Http {
    let url = format!("http://{addr}{path}");
    let (token, origin) = (token.map(str::to_owned), origin.map(str::to_owned));
    tokio::task::spawn_blocking(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .build()
            .into();
        let mut response = match body {
            Some(body) => {
                let mut req = agent.post(&url).header("Content-Type", "application/json");
                if let Some(token) = &token {
                    req = req.header("Authorization", format!("Bearer {token}"));
                }
                if let Some(origin) = &origin {
                    req = req.header("Origin", origin.as_str());
                }
                req.send(body).unwrap()
            }
            None => {
                let mut req = agent.get(&url);
                if let Some(token) = &token {
                    req = req.header("Authorization", format!("Bearer {token}"));
                }
                if let Some(origin) = &origin {
                    req = req.header("Origin", origin.as_str());
                }
                req.call().unwrap()
            }
        };
        Http {
            status: response.status().as_u16(),
            body: response.body_mut().read_to_string().unwrap(),
        }
    })
    .await
    .unwrap()
}

pub struct RawReply {
    pub status: u16,
    pub body: Vec<u8>,
}

pub async fn http_bytes(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    origin: Option<&str>,
    body: Option<Vec<u8>>,
) -> RawReply {
    let url = format!("http://{addr}{path}");
    let method = method.to_owned();
    let (token, origin) = (token.map(str::to_owned), origin.map(str::to_owned));
    tokio::task::spawn_blocking(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .build()
            .into();
        let mut req = ureq::http::Request::builder()
            .method(method.as_str())
            .uri(&url);
        if method == "POST" || method == "PUT" {
            req = req.header("Content-Type", "application/json");
        }
        if let Some(token) = &token {
            req = req.header("Authorization", format!("Bearer {token}"));
        }
        if let Some(origin) = &origin {
            req = req.header("Origin", origin.as_str());
        }
        let request = req.body(body.unwrap_or_default()).unwrap();
        let mut response = agent.run(request).unwrap();
        RawReply {
            status: response.status().as_u16(),
            body: response.body_mut().read_to_vec().unwrap(),
        }
    })
    .await
    .unwrap()
}

pub async fn mcp_client(addr: SocketAddr, name: &str) -> McpClient {
    try_mcp_client(addr, name, None).await.unwrap()
}

pub async fn try_mcp_client(
    addr: SocketAddr,
    name: &str,
    token: Option<&str>,
) -> Result<McpClient, Box<dyn std::error::Error>> {
    let config = ClientConfig::new(
        ClientCapabilities::default(),
        Implementation::new(name, "1"),
    );
    let mut transport = StreamableHttpClientTransportConfig::with_uri(format!("http://{addr}/mcp"));
    if let Some(token) = token {
        transport = transport.auth_header(token);
    }
    Ok(config
        .serve(StreamableHttpClientTransport::from_config(transport))
        .await?)
}

pub async fn call(client: &McpClient, tool: &'static str, args: Value) -> CallToolResult {
    let args = args.as_object().unwrap().clone();
    client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args))
        .await
        .unwrap()
}

pub fn text_of(result: &CallToolResult) -> String {
    result.content[0].as_text().unwrap().text.clone()
}

pub async fn raw_post(addr: SocketAddr, host: Option<&str>, origin: Option<&str>) -> (u16, String) {
    let (status, _, body) = raw_request(addr, host, origin, None).await;
    (status, body)
}

pub async fn raw_request(
    addr: SocketAddr,
    host: Option<&str>,
    origin: Option<&str>,
    authorization: Option<&str>,
) -> (u16, String, String) {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"raw","version":"1"}}}"#;
    let host = host.map(|h| format!("Host: {h}\r\n")).unwrap_or_default();
    let origin = origin
        .map(|o| format!("Origin: {o}\r\n"))
        .unwrap_or_default();
    let auth = authorization
        .map(|a| format!("Authorization: {a}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "POST /mcp HTTP/1.1\r\n{host}{origin}{auth}Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut data = Vec::new();
    let mut chunk = [0u8; 1024];
    while let Ok(Ok(n)) =
        tokio::time::timeout(Duration::from_millis(500), stream.read(&mut chunk)).await
    {
        if n == 0 {
            break;
        }
        data.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(&data).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .map(|(h, b)| (h.to_owned(), b.to_owned()))
        .unwrap_or_default();
    (status, head, body)
}

pub async fn local_attach(
    storage: &dyn Storage,
    blobs: &BlobStore,
    owner: (uuid::Uuid, AttachmentOwner),
    bytes: &str,
    caption: &str,
) -> String {
    let sha = text_hash(bytes);
    blobs.put(&sha, bytes.as_bytes()).unwrap();
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let changes = [
        Change::BlobCreate(
            blob_id(&sha),
            BlobCreate {
                v: PAYLOAD_V,
                sha256: sha.clone(),
                mime: "image/png".to_owned(),
                size: bytes.len() as i64,
                created_at: at,
            },
        ),
        Change::AttachmentAdd(
            owner.0,
            AttachmentAdd {
                v: PAYLOAD_V,
                owner: owner.1,
                blob_sha256: sha.clone(),
                caption: Some(caption.to_owned()),
                created_at: at,
            },
        ),
    ];
    let mut tx = storage.begin_write().await.unwrap();
    tx.insert_blob(&NewBlob {
        sha256: sha.clone(),
        mime: "image/png".to_owned(),
        size: bytes.len() as i64,
        at_ms: at,
    })
    .await
    .unwrap();
    tx.insert_attachment(&NewAttachment {
        owner_id: owner.0,
        owner: owner.1,
        blob_sha256: sha.clone(),
        caption: Some(caption.to_owned()),
        at_ms: at,
    })
    .await
    .unwrap();
    for (k, change) in changes.into_iter().enumerate() {
        let record = ChangeRecord {
            change_id: uuid::Uuid::now_v7(),
            device_id: storage.device_id().to_owned(),
            hlc: Hlc {
                ms: at as u64,
                counter: k as u16,
            },
            change,
        };
        tx.append_change(&record).await.unwrap();
        let stamp = Stamp {
            hlc: record.hlc,
            device_id: record.device_id.clone(),
        };
        for (field, rule) in record.change.stamp_slots() {
            tx.claim(record.change.entity_id(), field, &stamp, rule)
                .await
                .unwrap();
        }
    }
    tx.commit().await.unwrap();
    sha
}
