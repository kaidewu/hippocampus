use crate::common;
use crate::replica;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use common::engines::{PgEngine, SqliteEngine};
use common::{TestCloud, cloud_link, device_token, ms_timing, spawn_cloud_on, sync_service_with};
use hippocampus::domain::ErrorCode;
use hippocampus::schemas::{
    ForgetRequest, ForgetResponse, LinkDir, MergePair, MergeRequest, MergeResponse, ReadInput,
    ReadOutput, RememberOutcome,
};
use hippocampus::services::{MemoryService, SemanticService, ServiceError, SyncService};
use hippocampus::storage::Storage;
use hippocampus::sync::client::SyncClient;
use replica::Replica;
use serde_json::json;
use tokio_util::sync::CancellationToken;

struct Dev {
    r: Replica,
    memory: Arc<MemoryService>,
    sync: Arc<SyncService>,
}

async fn join(cloud: &TestCloud, name: &str) -> Dev {
    let (id, token) = device_token(cloud, name).await;
    let client = SyncClient::new(&cloud_link(cloud, id, &token)).unwrap();
    let r = Replica::open().await;
    let storage: Arc<dyn Storage> = r.storage.clone();
    let memory = Arc::new(
        MemoryService::open(storage, Arc::new(SemanticService::off()))
            .await
            .unwrap(),
    );
    let blobs = hippocampus::storage::blob::BlobStore::beside(&r.path);
    let sync = sync_service_with(
        memory.clone(),
        r.storage.clone(),
        client,
        blobs,
        ms_timing(),
    );
    Dev { r, memory, sync }
}

impl Dev {
    async fn cycle(&self) {
        self.sync
            .run_cycle(&CancellationToken::new())
            .await
            .unwrap();
    }

    async fn remember(&self, input: serde_json::Value) -> RememberOutcome {
        self.r.remember(input).await
    }

    async fn card(&self, handle: &str) -> hippocampus::schemas::NodeCard {
        let input = ReadInput {
            handle: handle.to_owned(),
            offset: None,
        };
        match self.memory.read(input).await.unwrap() {
            ReadOutput::Node(card) => card,
            other => panic!("expected node card, got {other:?}"),
        }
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

    async fn merge(&self, a: &str, b: &str) -> MergePair {
        let request = |confirm| MergeRequest {
            v: 1,
            a: a.to_owned(),
            b: b.to_owned(),
            confirm,
        };
        let MergeResponse::Preview(p) = self.memory.merge(request(None)).await.unwrap() else {
            panic!("expected preview");
        };
        let done = self.memory.merge(request(Some(p.pair))).await.unwrap();
        assert!(matches!(done, MergeResponse::Done(_)));
        p.pair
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

fn names(card: &hippocampus::schemas::NodeCard) -> Vec<&str> {
    let mut others: Vec<&str> = card.edges.iter().map(|e| e.other_name.as_str()).collect();
    others.sort_unstable();
    others
}

async fn assert_merged(d: &Dev, ceramics: &str) {
    let card = d.card(ceramics).await;
    assert_eq!(card.name, "Pottery");
    for alias in ["Ceramics", "ceramica", "keramik"] {
        assert!(card.aliases.iter().any(|a| a == alias), "alias {alias}");
    }
    assert_eq!(names(&card), ["Ivo Lind", "Pia Lund"]);
    assert!(card.edges.iter().all(|e| e.dir == LinkDir::Out));
}

async fn scenario(cloud: TestCloud, cloud_probe: Probe) {
    let a = join(&cloud, "device-a").await;
    let b = join(&cloud, "device-b").await;

    let first = a
        .remember(json!({
            "text": "Invented note about Pottery.",
            "entities": [{"type": "Theme", "name": "Pottery", "summary": "Pots."}]
        }))
        .await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    let second = a
        .remember(json!({
            "text": "Invented note about Ceramics and Ivo Lind.",
            "entities": [
                {"type": "Theme", "name": "Ceramics", "aliases": ["ceramica"]},
                {"type": "Person", "name": "Ivo Lind"}
            ],
            "links": [{"from": "Ceramics", "type": "related_to", "to": "Ivo Lind", "note": "teaches"}]
        }))
        .await;
    let pottery = first.nodes[0].handle.clone();
    let ceramics = second.nodes[0].handle.clone();
    a.cycle().await;
    b.cycle().await;
    a.cycle().await;
    assert_eq!(a.r.dump().await, b.r.dump().await);

    b.remember(json!({
        "text": "Invented note about Ceramics and Pia Lund.",
        "entities": [
            {"type": "Theme", "name": "Ceramics", "aliases": ["keramik"]},
            {"type": "Person", "name": "Pia Lund"}
        ],
        "links": [{"from": "Ceramics", "type": "related_to", "to": "Pia Lund", "note": "studies"}]
    }))
    .await;
    let pair = a.merge(&pottery, &ceramics).await;
    assert_ne!(pair.survivor, pair.loser);

    for d in [&a, &b, &a, &b] {
        d.cycle().await;
    }
    for d in [&a, &b] {
        assert_merged(d, &ceramics).await;
        assert_merged(d, &pottery).await;
    }
    assert_eq!(a.r.dump().await, b.r.dump().await);
    let redirects = "SELECT count(*) FROM node_redirects";
    for probe in [
        Probe::Sqlite(a.r.path.clone()),
        Probe::Sqlite(b.r.path.clone()),
    ] {
        assert_eq!(probe.count(redirects).await, 1);
    }
    let rows = "SELECT count(*) FROM changes WHERE entity = 'node' AND op = 'merge'";
    assert_eq!(cloud_probe.count(rows).await, 1);
    assert_eq!(cloud_probe.count(redirects).await, 1);

    a.forget(&pottery).await;
    for d in [&a, &b, &a, &b] {
        d.cycle().await;
    }
    let themes = "SELECT count(*) FROM nodes WHERE type = 'Theme'";
    for d in [&a, &b] {
        assert_eq!(d.read_code(&pottery).await, ErrorCode::Forgotten);
        assert_eq!(d.read_code(&ceramics).await, ErrorCode::Forgotten);
        let probe = Probe::Sqlite(d.r.path.clone());
        assert_eq!(probe.count(themes).await, 0);
        assert_eq!(probe.count(redirects).await, 0);
    }
    assert_eq!(a.r.dump().await, b.r.dump().await);
    cloud.shutdown.cancel();
}

#[tokio::test]
async fn merge_converges_across_replicas_sqlite_cloud() {
    let engine = SqliteEngine(tempfile::tempdir().unwrap());
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let path = engine.0.path().to_owned();
    scenario(cloud, Probe::Sqlite(path.join("cloud.db"))).await;
}

#[tokio::test]
async fn merge_converges_across_replicas_pg_cloud() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let pool = sqlx::PgPool::connect_with(engine.options()).await.unwrap();
    scenario(cloud, Probe::Pg(pool)).await;
}
