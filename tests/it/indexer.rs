use std::sync::Arc;
use std::time::Duration;

use hippocampus::recall::chunk::{chunk_document, index_version};
use hippocampus::recall::{EmbeddingEngine, ModelManager};
use hippocampus::schemas::{RememberInput, SemanticState};
use hippocampus::services::{Indexer, MemoryService, PassReport, SemanticService};
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{EmbedOwner, Storage};
use serde_json::{Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct Env {
    storage: Arc<dyn Storage>,
    memory: MemoryService,
    pool: SqlitePool,
    _dir: TempDir,
}

async fn env() -> Env {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("h.db");
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&path).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    Env {
        storage,
        memory,
        pool,
        _dir: dir,
    }
}

fn engine() -> Option<Arc<EmbeddingEngine>> {
    let dir = std::env::var("HIPPOCAMPUS_MODEL_DIR").ok()?;
    let paths = ModelManager::new(dir).verify().expect("model files verify");
    Some(Arc::new(
        EmbeddingEngine::load(&paths).expect("engine loads"),
    ))
}

async fn remember(e: &Env, v: Value) {
    let input: RememberInput = serde_json::from_value(v).unwrap();
    e.memory.remember(input, "test").await.unwrap();
}

fn long_text() -> String {
    "The pottery studio smelled of wet clay and rain. ".repeat(60)
}

async fn seed(e: &Env) {
    remember(
        e,
        json!({
            "text": "A short note about the Saturday class.",
            "entities": [
                {"type": "Person", "name": "Ana Ruiz", "summary": "Friend from the pottery class."},
                {"type": "Theme", "name": "Pottery", "aliases": ["ceramica"]}
            ]
        }),
    )
    .await;
    remember(
        e,
        json!({"text": long_text(), "entities": [{"type": "Place", "name": "Studio Nine"}]}),
    )
    .await;
}

async fn semantic(e: &Env, engine: &Arc<EmbeddingEngine>, version: &str) -> Arc<SemanticService> {
    let open = SemanticService::open(e.storage.as_ref(), Some(engine.clone()), version);
    Arc::new(open.await.unwrap())
}

fn indexer(e: &Env, s: &Arc<SemanticService>, version: &str) -> Indexer {
    Indexer::new(e.storage.clone(), s.clone(), version.to_owned())
}

async fn expected_chunks(e: &Env) -> u32 {
    let sources = e.storage.embed_sources().await.unwrap();
    let mut total = 0;
    for d in sources.docs {
        let row = e.storage.document(d.id).await.unwrap().unwrap();
        total += chunk_document(&row.text).len() as u32;
    }
    total
}

async fn count(e: &Env, table: &str) -> i64 {
    let sql = match table {
        "changes" => "SELECT count(*) FROM changes",
        _ => "SELECT count(*) FROM embeddings",
    };
    sqlx::query_scalar(sql).fetch_one(&e.pool).await.unwrap()
}

#[tokio::test]
async fn off_without_engine() {
    assert_eq!(SemanticService::off().state(), SemanticState::Off);
    let e = env().await;
    let s = SemanticService::open(e.storage.as_ref(), None, "v")
        .await
        .unwrap();
    assert_eq!(s.state(), SemanticState::Off);
    let report = indexer(&e, &Arc::new(s), "v")
        .pass(&CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(report, PassReport::default());
}

#[tokio::test]
#[ignore]
async fn first_pass_embeds_everything_then_nothing() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    seed(&e).await;
    let v = index_version();
    let s = semantic(&e, &engine, &v).await;
    let ix = indexer(&e, &s, &v);
    assert_eq!(s.state(), SemanticState::Pending);
    let sources = e.storage.embed_sources().await.unwrap();
    let first = ix.pass(&CancellationToken::new()).await.unwrap();
    assert_eq!(first.nodes as usize, sources.nodes.len());
    assert_eq!(first.docs as usize, sources.docs.len());
    assert_eq!(first.chunks, expected_chunks(&e).await);
    assert!(!first.cancelled);
    assert_eq!(s.state(), SemanticState::On);
    let second = ix.pass(&CancellationToken::new()).await.unwrap();
    assert_eq!(second, PassReport::default());
}

#[tokio::test]
#[ignore]
async fn changed_nodes_and_tombstones_are_picked_up() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    seed(&e).await;
    let v = index_version();
    let s = semantic(&e, &engine, &v).await;
    let ix = indexer(&e, &s, &v);
    ix.pass(&CancellationToken::new()).await.unwrap();

    remember(
        &e,
        json!({"entities": [{"type": "Theme", "name": "Pottery", "summary": "Weekend hobby."}]}),
    )
    .await;
    let r = ix.pass(&CancellationToken::new()).await.unwrap();
    assert_eq!((r.nodes, r.docs), (1, 0));

    remember(
        &e,
        json!({"entities": [{"type": "Theme", "name": "Pottery", "aliases": ["clay work"]}]}),
    )
    .await;
    let r = ix.pass(&CancellationToken::new()).await.unwrap();
    assert_eq!((r.nodes, r.docs), (1, 0));

    let id: Vec<u8> = sqlx::query_scalar("SELECT id FROM nodes WHERE name = 'Studio Nine'")
        .fetch_one(&e.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE nodes SET deleted_at = 1 WHERE id = ?1")
        .bind(&id)
        .execute(&e.pool)
        .await
        .unwrap();
    let r = ix.pass(&CancellationToken::new()).await.unwrap();
    assert_eq!((r.dropped, r.nodes, r.docs), (1, 0, 0));
    let uuid = Uuid::from_slice(&id).unwrap();
    assert!(s.vectors().content_hash(EmbedOwner::Node, uuid).is_none());
    let rows = e.storage.load_embeddings(&v).await.unwrap();
    assert!(rows.iter().all(|o| o.id != uuid));
}

#[tokio::test]
#[ignore]
async fn version_change_reembeds_everything() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    seed(&e).await;
    let v = index_version();
    let s = semantic(&e, &engine, &v).await;
    let done = indexer(&e, &s, &v)
        .pass(&CancellationToken::new())
        .await
        .unwrap();

    let other = semantic(&e, &engine, "test-other").await;
    assert_eq!(other.state(), SemanticState::Pending);
    assert_eq!(other.vectors().len(), (0, 0));
    let again = indexer(&e, &other, "test-other")
        .pass(&CancellationToken::new())
        .await
        .unwrap();
    assert_eq!((again.nodes, again.docs), (done.nodes, done.docs));
    assert_eq!(other.state(), SemanticState::On);

    let reopened = semantic(&e, &engine, &v).await;
    assert_eq!(reopened.vectors().len(), (0, 0));
}

#[tokio::test]
#[ignore]
async fn pass_never_appends_changes() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    seed(&e).await;
    let (changes, generation) = (count(&e, "changes").await, e.storage.commit_generation());
    let v = index_version();
    let s = semantic(&e, &engine, &v).await;
    indexer(&e, &s, &v)
        .pass(&CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(count(&e, "changes").await, changes);
    assert_eq!(e.storage.commit_generation(), generation);
    assert!(count(&e, "embeddings").await > 0);
}

#[tokio::test]
#[ignore]
async fn pre_cancelled_pass_writes_nothing() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    seed(&e).await;
    let v = index_version();
    let s = semantic(&e, &engine, &v).await;
    let cancel = CancellationToken::new();
    cancel.cancel();
    let r = indexer(&e, &s, &v).pass(&cancel).await.unwrap();
    assert!(r.cancelled);
    assert_eq!((r.nodes, r.docs, r.chunks), (0, 0, 0));
    assert_eq!(count(&e, "embeddings").await, 0);
    assert_eq!(s.state(), SemanticState::Pending);
}

#[tokio::test]
#[ignore]
async fn restart_resumes_without_reembedding() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    seed(&e).await;
    let v = index_version();
    let s = semantic(&e, &engine, &v).await;
    indexer(&e, &s, &v)
        .pass(&CancellationToken::new())
        .await
        .unwrap();

    let restarted = semantic(&e, &engine, &v).await;
    assert_eq!(restarted.state(), SemanticState::Pending);
    let r = indexer(&e, &restarted, &v)
        .pass(&CancellationToken::new())
        .await
        .unwrap();
    assert_eq!((r.nodes, r.docs, r.chunks), (0, 0, 0));
    assert_eq!(restarted.state(), SemanticState::On);
}

#[tokio::test]
#[ignore]
async fn spawn_loop_reaches_on_and_stops_on_cancel() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    seed(&e).await;
    let v = index_version();
    let s = semantic(&e, &engine, &v).await;
    let shutdown = CancellationToken::new();
    let handle = indexer(&e, &s, &v).spawn(shutdown.clone());
    wait_for(Duration::from_secs(30), || s.state() == SemanticState::On).await;

    remember(
        &e,
        json!({"entities": [{"type": "Theme", "name": "Gardening", "summary": "Tomatoes on the balcony."}]}),
    )
    .await;
    let id: Vec<u8> = sqlx::query_scalar("SELECT id FROM nodes WHERE name = 'Gardening'")
        .fetch_one(&e.pool)
        .await
        .unwrap();
    let id = Uuid::from_slice(&id).unwrap();
    wait_for(Duration::from_secs(5), || {
        s.vectors().content_hash(EmbedOwner::Node, id).is_some()
    })
    .await;

    shutdown.cancel();
    tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("indexer stops")
        .unwrap();
}

async fn wait_for(limit: Duration, ready: impl Fn() -> bool) {
    let deadline = tokio::time::Instant::now() + limit;
    while !ready() {
        assert!(tokio::time::Instant::now() < deadline, "timed out");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
