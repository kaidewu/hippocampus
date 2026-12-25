use crate::common;
use crate::replica;

use std::path::PathBuf;
use std::sync::Arc;

use common::engines::{PgEngine, SqliteEngine};
use common::{TestCloud, cloud_link, device_token, ms_timing, spawn_cloud_on, sync_service_with};
use hippocampus::schemas::{ForgetConversationRequest, ForgetConversationResponse, RecallInput};
use hippocampus::services::{
    CaptureOutcome, Captured, MemoryService, RecallService, SemanticService, SyncService,
};
use hippocampus::storage::blob::{BlobStore, hex_digest};
use hippocampus::storage::{Purge, Storage};
use hippocampus::sync::client::SyncClient;
use replica::Replica;
use tokio_util::sync::CancellationToken;

const SESSION: &str = "7f1d2c3b-0a4e-4c5d-9e8f-112233445566";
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

fn line(kind: &str, text: &str, ts: &str) -> String {
    format!(
        "{{\"type\":\"{kind}\",\"message\":{{\"content\":\"{text}\"}},\"timestamp\":\"{ts}\"}}\n"
    )
}

fn transcript(extra: usize) -> Vec<u8> {
    let mut out = format!("{{\"type\":\"custom-title\",\"customTitle\":\"Kite day {CANARY}\"}}\n");
    out += &line(
        "user",
        &format!("Plan a kite day with Pia Lund {CANARY}"),
        "2026-01-02T10:00:00.000Z",
    );
    out += &line(
        "assistant",
        "Sure, Ivo Lind can help.",
        "2026-01-02T10:00:05.000Z",
    );
    for i in 0..extra {
        out += &line("user", &format!("more {i}"), "2026-01-02T11:00:00.000Z");
        out += &line(
            "assistant",
            &format!("reply {i}"),
            "2026-01-02T11:00:01.000Z",
        );
    }
    out.into_bytes()
}

impl Dev {
    async fn cycle(&self) {
        self.sync
            .run_cycle(&CancellationToken::new())
            .await
            .unwrap();
    }

    async fn capture(&self, raw: &[u8]) -> CaptureOutcome {
        self.memory
            .capture(Captured {
                session_id: SESSION.into(),
                project: Some("kites".into()),
                raw: raw.to_vec(),
            })
            .await
            .unwrap()
    }

    async fn forget(&self) {
        let request = |confirm| ForgetConversationRequest {
            v: 1,
            session: SESSION.into(),
            confirm,
        };
        let ForgetConversationResponse::Preview(p) = self
            .memory
            .forget_conversation(request(None))
            .await
            .unwrap()
        else {
            panic!("expected preview");
        };
        let done = self
            .memory
            .forget_conversation(request(Some(p.target_id)))
            .await
            .unwrap();
        assert!(matches!(done, ForgetConversationResponse::Done(_)));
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
}

async fn rows(p: &Probe, sql: &str, want: i64, what: &str) {
    assert_eq!(p.count(sql).await, want, "{what}");
}

fn assert_blob_bytes(store: &BlobStore, sha: &str, raw: &[u8]) {
    assert_eq!(std::fs::read(store.path(sha).unwrap()).unwrap(), raw);
}

async fn scenario(cloud: TestCloud, cloud_probe: Probe) {
    let a = join(&cloud, "device-a").await;
    let b = join(&cloud, "device-b").await;
    let cloud_blobs = BlobStore::beside(&cloud.dir.join("h.db"));
    let probes = [
        Probe::Sqlite(a.r.path.clone()),
        Probe::Sqlite(b.r.path.clone()),
        cloud_probe,
    ];
    let (raw1, raw2, raw3) = (transcript(0), transcript(1), transcript(2));
    let shas = [&raw1, &raw2, &raw3].map(|r| hex_digest(r));

    assert!(matches!(
        a.capture(&raw1).await,
        CaptureOutcome::Captured { turns: 2 }
    ));
    for d in [&a, &b, &a] {
        d.cycle().await;
    }
    for p in &probes {
        rows(p, "SELECT count(*) FROM conversations", 1, "one row").await;
        rows(p, "SELECT count(*) FROM blobs", 1, "one blob").await;
        let sha = format!(
            "SELECT count(*) FROM conversations WHERE raw_sha256 = '{}'",
            shas[0]
        );
        rows(p, &sha, 1, "row carries raw sha").await;
    }
    assert_blob_bytes(&b.blobs, &shas[0], &raw1);
    assert_blob_bytes(&cloud_blobs, &shas[0], &raw1);
    assert_eq!(a.r.dump().await, b.r.dump().await);
    assert_eq!(b.recall_canary().await, 0);

    assert!(matches!(
        a.capture(&raw2).await,
        CaptureOutcome::Captured { turns: 4 }
    ));
    for d in [&a, &b, &a] {
        d.cycle().await;
    }
    for p in &probes {
        rows(p, "SELECT count(*) FROM conversations", 1, "still one row").await;
        rows(
            p,
            "SELECT count(*) FROM conversations WHERE msg_count = 4 AND text LIKE '%more 0%'",
            1,
            "row updated",
        )
        .await;
        rows(p, "SELECT count(*) FROM blobs", 2, "two blobs").await;
    }
    assert_eq!(a.r.dump().await, b.r.dump().await);

    assert!(matches!(
        b.capture(&raw3).await,
        CaptureOutcome::Captured { turns: 6 }
    ));
    a.forget().await;
    for d in [&a, &b, &a, &b] {
        d.cycle().await;
    }

    let cloud_memory = MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap()
        .with_blobs(cloud_blobs.clone());
    for purge in [
        a.memory.purge_if_pending().await,
        b.memory.purge_if_pending().await,
        cloud_memory.purge_if_pending().await,
    ] {
        assert!(matches!(purge, Purge::Done | Purge::Clean));
    }

    let live = "SELECT count(*) FROM changes WHERE entity IN ('conversation', 'blob') \
                AND op <> 'redact' AND payload <> 'null'";
    let nulled = "SELECT count(*) FROM changes WHERE entity IN ('conversation', 'blob') \
                  AND op <> 'redact' AND payload = 'null'";
    let canary = format!(
        "SELECT count(*) FROM changes WHERE lower(CAST(payload AS TEXT)) LIKE '%{CANARY}%'"
    );
    for p in &probes {
        rows(p, "SELECT count(*) FROM conversations", 0, "no row").await;
        rows(p, "SELECT count(*) FROM blobs", 0, "no blob row").await;
        rows(p, nulled, 6, "three blobs and three sets scrubbed").await;
        rows(p, live, 0, "payloads scrubbed").await;
        rows(p, &canary, 0, "no canary in changes").await;
    }
    for sha in &shas {
        for store in [&a.blobs, &b.blobs, &cloud_blobs] {
            assert!(!store.has(sha).unwrap(), "blob file survived");
        }
    }
    assert_eq!(a.r.dump().await, b.r.dump().await);
    assert_eq!(a.recall_canary().await + b.recall_canary().await, 0);

    assert_eq!(b.capture(&raw3).await, CaptureOutcome::Forgotten);
    assert_eq!(b.capture(&raw1).await, CaptureOutcome::Forgotten);
    rows(
        &probes[1],
        "SELECT count(*) FROM changes WHERE pushed = 0",
        0,
        "nothing pending",
    )
    .await;
    rows(
        &probes[1],
        "SELECT count(*) FROM conversations",
        0,
        "still no row",
    )
    .await;
    cloud.shutdown.cancel();
}

#[tokio::test]
async fn capture_converges_across_replicas_sqlite_cloud() {
    let engine = SqliteEngine(tempfile::tempdir().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let path = engine.0.path().join("cloud.db");
    scenario(cloud, Probe::Sqlite(path)).await;
}

#[tokio::test]
async fn capture_converges_across_replicas_pg_cloud() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let pool = sqlx::PgPool::connect_with(engine.options()).await.unwrap();
    scenario(cloud, Probe::Pg(pool)).await;
}
