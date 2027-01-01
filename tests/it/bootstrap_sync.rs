use crate::common;
use crate::replica;

use std::sync::Arc;

use common::{TestCloud, cloud_link, device_token, ms_timing, spawn_cloud, sync_service_with};
use hippocampus::domain::change::{AttachmentAdd, BlobCreate, PAYLOAD_V};
use hippocampus::domain::{AttachmentOwner, Change, HandleKind, blob_id, text_hash};
use hippocampus::schemas::config::CloudLink;
use hippocampus::schemas::sync::Progress;
use hippocampus::schemas::{CycleReport, PushRequest, SyncErrorKind, WIRE_V};
use hippocampus::services::SyncService;
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use hippocampus::sync::client::{SyncClient, SyncError};
use hippocampus::sync::wire;
use replica::{Replica, dump_path, rec};
use serde_json::json;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const NOTES: usize = 420;

struct Dev {
    r: Replica,
    sync: Arc<SyncService>,
    blobs: BlobStore,
    link: CloudLink,
}

async fn join(cloud: &TestCloud, name: &str) -> Dev {
    let (id, token) = device_token(cloud, name).await;
    let link = cloud_link(cloud, id, &token);
    let r = Replica::open().await;
    let blobs = BlobStore::beside(&r.path);
    let client = SyncClient::new(&link).unwrap();
    let sync = sync_service_with(
        r.memory.clone(),
        r.storage.clone(),
        client,
        blobs.clone(),
        ms_timing(),
    );
    Dev {
        r,
        sync,
        blobs,
        link,
    }
}

fn cloud_blobs(cloud: &TestCloud) -> BlobStore {
    BlobStore::beside(&cloud.dir.join("h.db"))
}

async fn cloud_dump(cloud: &TestCloud) -> String {
    dump_path(&cloud.dir.join("h.db")).await
}

async fn seed_notes(r: &Replica, tag: &str, count: usize) {
    for i in 0..count {
        r.remember(json!({
            "text": format!("{tag} {i} stopped by for tea."),
            "entities": [{
                "type": "Person",
                "name": format!("{tag} Visitor {i}"),
                "summary": format!("Invented guest number {i}.")
            }]
        }))
        .await;
    }
}

async fn first_document(r: &Replica) -> Uuid {
    let pool = r.pool().await;
    let id = sqlx::query_scalar::<_, Uuid>("SELECT id FROM documents ORDER BY id LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    id
}

fn blob_text(tag: &str, n: usize) -> String {
    format!("invented bytes {tag} {n} {}", "x".repeat(300 + n))
}

async fn local_blob(d: &Dev, n: u128, text: &str, owner: Uuid) -> String {
    let sha = text_hash(text);
    d.blobs.put(&sha, text.as_bytes()).unwrap();
    let at = 1_700_000_000_000;
    let blob = BlobCreate {
        v: PAYLOAD_V,
        sha256: sha.clone(),
        mime: "image/png".to_owned(),
        size: text.len() as i64,
        created_at: at,
    };
    let add = AttachmentAdd {
        v: PAYLOAD_V,
        owner: AttachmentOwner::Document,
        blob_sha256: sha.clone(),
        caption: None,
        created_at: at,
    };
    let device = d.r.log_after(0).await[0].record.device_id.clone();
    let changes = [
        Change::BlobCreate(blob_id(&sha), blob),
        Change::AttachmentAdd(owner, add),
    ];
    let records: Vec<_> = changes
        .into_iter()
        .enumerate()
        .map(|(k, change)| {
            let id = (1u128 << 100) + n * 2 + k as u128;
            rec(id, &device, at as u64 + n as u64, k as u16, change)
        })
        .collect();
    d.r.apply(&records).await.unwrap();
    let pool = d.r.pool().await;
    sqlx::query("UPDATE changes SET pushed = 0 WHERE entity IN ('blob', 'attachment')")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    sha
}

async fn cycle(d: &Dev) -> Result<CycleReport, SyncError> {
    d.sync.run_cycle(&CancellationToken::new()).await
}

async fn seeded_cloud(dir: &TempDir) -> (TestCloud, Dev, Vec<String>) {
    let cloud = spawn_cloud(dir.path()).await;
    let a = join(&cloud, "laptop").await;
    seed_notes(&a.r, "Alpha", NOTES).await;
    let doc = first_document(&a.r).await;
    let mut shas = Vec::new();
    for n in 0..3 {
        shas.push(local_blob(&a, n as u128, &blob_text("seed", n), doc).await);
    }
    let report = cycle(&a).await.unwrap();
    assert!(report.pushed >= 1000, "pushed {}", report.pushed);
    (cloud, a, shas)
}

fn assert_blobs_valid(store: &BlobStore, shas: &[String]) {
    for sha in shas {
        assert!(store.has(sha).unwrap(), "missing {sha}");
        let bytes = std::fs::read(store.path(sha).unwrap()).unwrap();
        assert_eq!(&text_hash(std::str::from_utf8(&bytes).unwrap()), sha);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_device_bootstrap_matches_cloud() {
    let dir = TempDir::new().unwrap();
    let (cloud, _a, shas) = seeded_cloud(&dir).await;
    let b = join(&cloud, "phone").await;
    let report = b
        .sync
        .bootstrap(&CancellationToken::new(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(report.cycle.pushed, 0);
    assert_eq!(report.cycle.duplicates, 0);
    assert_eq!(report.blobs.downloaded, 3);
    assert_eq!(report.blobs.missing, 0);
    assert_eq!(b.r.dump().await, cloud_dump(&cloud).await);
    assert_blobs_valid(&b.blobs, &shas);
    assert_eq!(b.sync.status().await.unwrap().blobs_missing, 0);
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn killed_bootstrap_resumes_without_duplicates() {
    let dir = TempDir::new().unwrap();
    let (cloud, _a, _) = seeded_cloud(&dir).await;
    let b = join(&cloud, "phone").await;
    let cancel = CancellationToken::new();
    let trip = cancel.clone();
    b.sync
        .bootstrap(&cancel, &mut |p| {
            if matches!(p, Progress::Changes { .. }) {
                trip.cancel();
            }
        })
        .await
        .unwrap();
    let cursor = b.r.storage.pull_cursor().await.unwrap();
    let head = cloud.storage.changes_head().await.unwrap();
    assert!(0 < cursor && cursor < head, "cursor {cursor} head {head}");
    let report = b
        .sync
        .bootstrap(&CancellationToken::new(), &mut |_| {})
        .await
        .unwrap();
    assert_eq!(report.cycle.duplicates, 0);
    assert_eq!(b.r.dump().await, cloud_dump(&cloud).await);
    assert_eq!(
        b.r.log_after(0).await.len(),
        cloud.storage.changes_after(0, 100_000).await.unwrap().len()
    );
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn progress_events_monotonic_and_end_at_head() {
    let dir = TempDir::new().unwrap();
    let (cloud, _a, _) = seeded_cloud(&dir).await;
    let b = join(&cloud, "phone").await;
    let mut events = Vec::new();
    b.sync
        .bootstrap(&CancellationToken::new(), &mut |p| events.push(p))
        .await
        .unwrap();
    let cursors: Vec<(i64, i64)> = events
        .iter()
        .filter_map(|p| match p {
            Progress::Changes { cursor, head } => Some((*cursor, *head)),
            _ => None,
        })
        .collect();
    assert!(cursors.len() >= 3, "{cursors:?}");
    assert!(cursors.windows(2).all(|w| w[0].0 <= w[1].0));
    let head = cloud.storage.changes_head().await.unwrap();
    assert_eq!(*cursors.last().unwrap(), (head, head));
    let blobs: Vec<(u32, u32)> = events
        .iter()
        .filter_map(|p| match p {
            Progress::Blobs { done, total } => Some((*done, *total)),
            _ => None,
        })
        .collect();
    assert!(blobs.windows(2).all(|w| w[0].0 <= w[1].0));
    assert_eq!(*blobs.last().unwrap(), (3, 3));
    cloud.shutdown.cancel();
}

async fn push_blob_meta(d: &Dev, n: u128, text: &str) -> String {
    let sha = text_hash(text);
    let blob = BlobCreate {
        v: PAYLOAD_V,
        sha256: sha.clone(),
        mime: "image/png".to_owned(),
        size: text.len() as i64,
        created_at: 1_700_000_000_000,
    };
    let change = rec(
        n,
        "dev-raw",
        1_700_000_000_000 + n as u64,
        0,
        Change::BlobCreate(blob_id(&sha), blob),
    );
    let request = PushRequest {
        v: WIRE_V,
        changes: vec![wire::encode(&change).unwrap()],
    };
    let client = SyncClient::new(&d.link).unwrap();
    tokio::task::spawn_blocking(move || client.push(&request))
        .await
        .unwrap()
        .unwrap();
    sha
}

#[tokio::test(flavor = "multi_thread")]
async fn blob_uploaded_after_metadata() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let a = join(&cloud, "laptop").await;
    seed_notes(&a.r, "Alpha", 1).await;
    let doc = first_document(&a.r).await;
    let text = blob_text("up", 1);
    let sha = local_blob(&a, 1, &text, doc).await;
    assert!(!cloud_blobs(&cloud).has(&sha).unwrap());
    cycle(&a).await.unwrap();
    assert_eq!(
        cloud.storage.blob_size(&sha).await.unwrap(),
        Some(text.len() as i64)
    );
    assert_blobs_valid(&cloud_blobs(&cloud), &[sha]);
    assert_eq!(a.sync.status().await.unwrap().blobs_missing, 0);
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_blob_retried_next_cycle() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let a = join(&cloud, "laptop").await;
    let b = join(&cloud, "phone").await;
    let text = blob_text("late", 2);
    let sha = push_blob_meta(&a, 2, &text).await;
    cycle(&b).await.unwrap();
    assert_eq!(b.sync.status().await.unwrap().blobs_missing, 1);
    assert!(!b.blobs.has(&sha).unwrap());

    cloud_blobs(&cloud).put(&sha, text.as_bytes()).unwrap();
    cycle(&b).await.unwrap();
    assert_eq!(b.sync.status().await.unwrap().blobs_missing, 0);
    assert_blobs_valid(&b.blobs, std::slice::from_ref(&sha));

    std::fs::remove_file(cloud_blobs(&cloud).path(&sha).unwrap()).unwrap();
    cycle(&b).await.unwrap();
    assert!(
        !cloud_blobs(&cloud).has(&sha).unwrap(),
        "clean phase must not rerun"
    );
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn corrupt_download_not_stored() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let a = join(&cloud, "laptop").await;
    let b = join(&cloud, "phone").await;
    let text = blob_text("bad", 3);
    let sha = push_blob_meta(&a, 3, &text).await;
    let wrong = "y".repeat(text.len());
    let cloud_store = cloud_blobs(&cloud);
    std::fs::create_dir_all(cloud_store.root()).unwrap();
    std::fs::write(cloud_store.path(&sha).unwrap(), wrong).unwrap();
    cycle(&b).await.unwrap();
    assert_eq!(b.sync.status().await.unwrap().blobs_missing, 1);
    assert!(!b.blobs.has(&sha).unwrap());
    let leftovers = std::fs::read_dir(b.blobs.root())
        .map(|d| d.count())
        .unwrap_or(0);
    assert_eq!(leftovers, 0);
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
async fn handles_identical_after_bootstrap() {
    let dir = TempDir::new().unwrap();
    let (cloud, _a, _) = seeded_cloud(&dir).await;
    let b = join(&cloud, "phone").await;
    b.sync
        .bootstrap(&CancellationToken::new(), &mut |_| {})
        .await
        .unwrap();
    for (kind, sql) in [
        (HandleKind::Node, "SELECT handle FROM nodes ORDER BY id"),
        (
            HandleKind::Document,
            "SELECT handle FROM documents ORDER BY id",
        ),
    ] {
        let pool =
            SqlitePool::connect_with(SqliteConnectOptions::new().filename(cloud.dir.join("h.db")))
                .await
                .unwrap();
        let keys: Vec<String> = sqlx::query_scalar(sql).fetch_all(&pool).await.unwrap();
        pool.close().await;
        assert!(keys.len() >= NOTES);
        let want = cloud.storage.shortest_handles(kind, &keys).await.unwrap();
        let got = b.r.storage.shortest_handles(kind, &keys).await.unwrap();
        assert_eq!(got, want);
    }
    cloud.shutdown.cancel();
}

fn reply(code: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

async fn stub_cloud() -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let line = head.lines().next().unwrap_or_default();
                let out = if line.contains("/v1/blobs/missing") {
                    reply(401, r#"{"error":"unauthorized"}"#)
                } else {
                    let pull = r#"{"v":1,"changes":[],"next_cursor":0,"has_more":false,"head":0}"#;
                    reply(200, pull)
                };
                let _ = stream.write_all(out.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    addr
}

#[tokio::test(flavor = "multi_thread")]
async fn blob_phase_unauthorized_halts() {
    let addr = stub_cloud().await;
    let link = CloudLink {
        url: format!("http://{addr}"),
        token: "hpd_fake".to_owned(),
        token_id: Uuid::from_u128(1),
        authority: None,
    };
    let r = Replica::open().await;
    let blobs = BlobStore::beside(&r.path);
    let sync = sync_service_with(
        r.memory.clone(),
        r.storage.clone(),
        SyncClient::new(&link).unwrap(),
        blobs.clone(),
        ms_timing(),
    );
    let text = blob_text("auth", 4);
    let sha = text_hash(&text);
    blobs.put(&sha, text.as_bytes()).unwrap();
    let meta = BlobCreate {
        v: PAYLOAD_V,
        sha256: sha.clone(),
        mime: "image/png".to_owned(),
        size: text.len() as i64,
        created_at: 1_700_000_000_000,
    };
    r.apply(&[rec(
        4,
        "dev-raw",
        1_700_000_000_004,
        0,
        Change::BlobCreate(blob_id(&sha), meta),
    )])
    .await
    .unwrap();
    let err = sync.run_cycle(&CancellationToken::new()).await.unwrap_err();
    assert!(matches!(err, SyncError::Unauthorized), "{err:?}");
    let forced = sync.now().await.unwrap();
    assert_eq!(forced.error.unwrap().kind, SyncErrorKind::Unauthorized);
    assert!(forced.status.halted);
}

#[tokio::test(flavor = "multi_thread")]
async fn merge_pushes_then_pulls() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let a = join(&cloud, "laptop").await;
    let b = join(&cloud, "phone").await;
    seed_notes(&a.r, "Alpha", 20).await;
    seed_notes(&b.r, "Beta", 20).await;
    let a_sha = local_blob(&a, 1, &blob_text("a", 1), first_document(&a.r).await).await;
    let b_sha = local_blob(&b, 2, &blob_text("b", 2), first_document(&b.r).await).await;
    cycle(&a).await.unwrap();
    let report = b
        .sync
        .bootstrap(&CancellationToken::new(), &mut |_| {})
        .await
        .unwrap();
    assert!(report.cycle.pushed > 0 && report.cycle.applied > 0);
    cycle(&a).await.unwrap();
    let want = cloud_dump(&cloud).await;
    assert_eq!(a.r.dump().await, want);
    assert_eq!(b.r.dump().await, want);
    for store in [&a.blobs, &b.blobs, &cloud_blobs(&cloud)] {
        assert_blobs_valid(store, &[a_sha.clone(), b_sha.clone()]);
    }
    cloud.shutdown.cancel();
}
