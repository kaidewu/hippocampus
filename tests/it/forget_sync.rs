use crate::common;
use crate::replica;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::engines::{PgEngine, SqliteEngine};
use common::{
    TestCloud, cloud_link, device_token, local_attach, ms_timing, spawn_cloud_on, sync_service_with,
};
use hippocampus::domain::{AttachmentOwner, ErrorCode, parse_handle};
use hippocampus::schemas::{
    ForgetRequest, ForgetResponse, ReadInput, RecallInput, RememberOutcome,
};
use hippocampus::services::{
    MemoryService, RecallService, SemanticService, ServiceError, SyncService,
};
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::{Purge, Storage};
use hippocampus::sync::client::SyncClient;
use replica::{Replica, dump_path};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const CANARY: &str = "zqxkanarywombat";

struct Dev {
    r: Replica,
    memory: Arc<MemoryService>,
    sync: Arc<SyncService>,
    blobs: BlobStore,
}

async fn join(cloud: &TestCloud, name: &str) -> Dev {
    let (id, token) = device_token(cloud, name).await;
    let client = SyncClient::new(&cloud_link(cloud, id, &token)).unwrap();
    let r = Replica::open().await;
    let blobs = BlobStore::beside(&r.path);
    let storage: Arc<dyn Storage> = r.storage.clone();
    let memory = Arc::new(
        MemoryService::open(storage, Arc::new(SemanticService::off()))
            .await
            .unwrap()
            .with_blobs(blobs.clone()),
    );
    let sync = sync_service_with(
        memory.clone(),
        r.storage.clone(),
        client,
        blobs.clone(),
        ms_timing(),
    );
    Dev {
        r,
        memory,
        sync,
        blobs,
    }
}

impl Dev {
    async fn cycle(&self) {
        self.sync
            .run_cycle(&CancellationToken::new())
            .await
            .unwrap();
    }

    async fn remember(&self, input: serde_json::Value) -> RememberOutcome {
        let input = serde_json::from_value(input).unwrap();
        self.memory.remember(input, "test").await.unwrap()
    }

    async fn node_id(&self, handle: &str) -> Uuid {
        let (_, key) = parse_handle(handle).unwrap();
        self.r.storage.nodes_by_prefix(&key).await.unwrap()[0].id
    }

    async fn forget(&self, handle: &str) {
        let request = |confirm| ForgetRequest {
            v: 1,
            handle: handle.to_owned(),
            with_documents: false,
            confirm,
        };
        let ForgetResponse::Preview(p) = self.memory.forget(request(None)).await.unwrap() else {
            panic!("expected preview");
        };
        let done = self
            .memory
            .forget(request(Some(p.target_id)))
            .await
            .unwrap();
        assert!(matches!(done, ForgetResponse::Done(_)));
    }

    async fn read_code(&self, handle: &str) -> ErrorCode {
        let input = ReadInput {
            handle: handle.to_owned(),
            offset: None,
        };
        match self.memory.read(input).await.unwrap_err() {
            ServiceError::Invalid(issues) => issues[0].code,
            ServiceError::Storage(e) => panic!("storage error {e}"),
        }
    }

    async fn recall_canary(&self) -> usize {
        let storage: Arc<dyn Storage> = self.r.storage.clone();
        let recall = RecallService::open(storage, Arc::new(SemanticService::off()))
            .await
            .unwrap();
        let out = recall
            .recall(RecallInput {
                query: CANARY.to_owned(),
                focus: vec![],
                max_chars: None,
            })
            .await
            .unwrap();
        out.nodes.len() + out.docs.len()
    }
}

enum Probe {
    Sqlite(PathBuf),
    Pg(sqlx::PgPool),
}

impl Probe {
    async fn count(&self, sql: &str) -> i64 {
        match self {
            Probe::Sqlite(path) => {
                let opts = sqlx::sqlite::SqliteConnectOptions::new().filename(path);
                let pool = sqlx::SqlitePool::connect_with(opts).await.unwrap();
                let n = sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
                    .fetch_one(&pool)
                    .await
                    .unwrap();
                pool.close().await;
                n
            }
            Probe::Pg(pool) => sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
                .fetch_one(pool)
                .await
                .unwrap(),
        }
    }

    async fn assert_no_canary(&self) {
        match self {
            Probe::Sqlite(path) => {
                let dump = dump_path(path).await.to_ascii_lowercase();
                assert!(!dump.contains(CANARY), "canary in {path:?} dump");
                let changes = "SELECT count(*) FROM changes WHERE lower(CAST(payload AS TEXT)) LIKE '%zqxkanarywombat%'";
                assert_eq!(self.count(changes).await, 0, "canary in changes");
                for fts in ["node_fts", "doc_fts"] {
                    let sql = format!("SELECT count(*) FROM {fts} WHERE {fts} MATCH '{CANARY}'");
                    assert_eq!(self.count(&sql).await, 0, "canary in {fts}");
                }
            }
            Probe::Pg(pool) => {
                let tables: Vec<String> = sqlx::query_scalar(
                    "SELECT table_name::text FROM information_schema.tables \
                     WHERE table_schema = current_schema() AND table_type = 'BASE TABLE'",
                )
                .fetch_all(pool)
                .await
                .unwrap();
                assert!(tables.iter().any(|t| t == "changes"));
                for t in tables {
                    let sql = format!(
                        "SELECT count(*) FROM \"{t}\" WHERE \"{t}\"::text ILIKE '%{CANARY}%'"
                    );
                    assert_eq!(self.count(&sql).await, 0, "canary in table {t}");
                }
            }
        }
    }

    async fn assert_scrubbed(&self) {
        self.assert_no_canary().await;
        let orphan =
            "SELECT count(*) FROM embeddings WHERE owner_id IN (SELECT entity_id FROM tombstones)";
        assert_eq!(self.count(orphan).await, 0);
        assert_eq!(self.count("SELECT count(*) FROM blobs").await, 0);
        assert_eq!(self.count("SELECT count(*) FROM attachments").await, 0);
        assert_eq!(self.count("SELECT count(*) FROM edges").await, 1);
    }

    async fn tombstones(&self) -> i64 {
        self.count("SELECT count(*) FROM tombstones").await
    }
}

fn assert_no_canary_bytes(dir: &Path) {
    let mut checked = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !(name.ends_with(".db") || name.ends_with(".db-wal")) {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap().to_ascii_lowercase();
        let found = bytes.windows(CANARY.len()).any(|w| w == CANARY.as_bytes());
        assert!(!found, "canary bytes in {name}");
        checked += 1;
    }
    assert!(checked > 0, "no sqlite files under {dir:?}");
}

fn tombstone_section(dump: &str) -> &str {
    let from = dump.find("[tombstones]").unwrap();
    let rest = &dump[from..];
    let end = rest[1..].find("\n[").map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

fn assert_purged(purge: Purge) {
    assert!(matches!(purge, Purge::Done | Purge::Clean));
}

async fn scenario(cloud: TestCloud, cloud_probe: Probe, cloud_sqlite_dir: Option<PathBuf>) {
    let a = join(&cloud, "device-a").await;
    let b = join(&cloud, "device-b").await;
    let cloud_blobs = BlobStore::beside(&cloud.dir.join("h.db"));

    let first = a
        .remember(json!({
            "text": "Met Zorvak Telemar by the pier today. Pia Lund and Oskar Webb joined later.",
            "entities": [
                {"type": "Person", "name": "Zorvak Telemar", "aliases": [CANARY],
                 "summary": format!("A fisher known as {CANARY}.")},
                {"type": "Person", "name": "Pia Lund"},
                {"type": "Person", "name": "Oskar Webb"}
            ],
            "links": [
                {"from": "Zorvak Telemar", "type": "friend_of", "to": "Pia Lund",
                 "note": format!("met at the pier {CANARY}")},
                {"from": "Pia Lund", "type": "friend_of", "to": "Oskar Webb", "note": "neighbours"}
            ]
        }))
        .await;
    let node = first.nodes[0].handle.clone();
    let pia = first.nodes[1].handle.clone();
    let canary_doc = a
        .remember(json!({"text": format!("Archive drawer label {CANARY} in a drawer.")}))
        .await
        .document
        .unwrap()
        .handle;
    let zorvak = a.node_id(&node).await;
    let sha = local_attach(
        a.r.storage.as_ref(),
        &a.blobs,
        (zorvak, AttachmentOwner::Node),
        "invented photo bytes",
        &format!("photo caption {CANARY}"),
    )
    .await;

    a.cycle().await;
    b.cycle().await;
    a.cycle().await;
    assert!(b.blobs.has(&sha).unwrap());
    for d in [&a, &b] {
        assert!(d.r.dump().await.to_ascii_lowercase().contains(CANARY));
    }
    assert!(cloud_blobs.has(&sha).unwrap());

    b.remember(json!({
        "text": "Ilse Varga waved at Zorvak Telemar.",
        "entities": [
            {"type": "Person", "name": "Zorvak Telemar", "summary": format!("Now also {CANARY}.")},
            {"type": "Person", "name": "Ilse Varga"}
        ],
        "links": [{"from": "Zorvak Telemar", "type": "friend_of", "to": "Ilse Varga",
                   "note": format!("waved {CANARY}")}]
    }))
    .await;
    a.forget(&node).await;
    a.forget(&canary_doc).await;

    for d in [&a, &b, &a, &b] {
        d.cycle().await;
    }

    let cloud_memory = MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap()
        .with_blobs(cloud_blobs.clone());
    assert_purged(a.memory.purge_if_pending().await);
    assert_purged(b.memory.purge_if_pending().await);
    assert_purged(cloud_memory.purge_if_pending().await);

    if let Some(dir) = &cloud_sqlite_dir {
        for dir in [a.r.dir.path(), b.r.dir.path(), dir.as_path()] {
            assert_no_canary_bytes(dir);
        }
    }

    let probes = [
        Probe::Sqlite(a.r.path.clone()),
        Probe::Sqlite(b.r.path.clone()),
        cloud_probe,
    ];
    for probe in &probes {
        probe.assert_scrubbed().await;
    }
    let tombs = probes[0].tombstones().await;
    assert!(tombs >= 2);
    assert_eq!(probes[1].tombstones().await, tombs);
    assert_eq!(probes[2].tombstones().await, tombs);
    assert_eq!(a.r.dump().await, b.r.dump().await);
    if let Some(dir) = &cloud_sqlite_dir {
        let cloud_dump = dump_path(&dir.join("cloud.db")).await;
        assert_eq!(
            tombstone_section(&cloud_dump),
            tombstone_section(&a.r.dump().await)
        );
    }
    for d in [&a, &b] {
        assert!(d.blobs.list().unwrap().is_empty());
        assert_eq!(d.read_code(&node).await, ErrorCode::Forgotten);
        assert_eq!(d.read_code(&canary_doc).await, ErrorCode::Forgotten);
        assert_eq!(d.recall_canary().await, 0);
        assert!(
            d.r.storage
                .nodes_by_prefix(&parse_handle(&pia).unwrap().1)
                .await
                .unwrap()
                .len()
                == 1
        );
    }
    assert!(cloud_blobs.list().unwrap().is_empty());
    b.blobs.put(&sha, b"invented photo bytes").unwrap();
    b.cycle().await;
    assert!(
        b.blobs.list().unwrap().is_empty(),
        "cycle end sweeps dead blobs"
    );
    cloud.shutdown.cancel();
}

#[tokio::test]
async fn forget_converges_across_replicas_sqlite_cloud() {
    let engine = SqliteEngine(tempfile::tempdir().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let path = engine.0.path().to_owned();
    scenario(cloud, Probe::Sqlite(path.join("cloud.db")), Some(path)).await;
}

#[tokio::test]
async fn forget_converges_across_replicas_pg_cloud() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let pool = sqlx::PgPool::connect_with(engine.options()).await.unwrap();
    scenario(cloud, Probe::Pg(pool), None).await;
}
