use crate::agentk_fixture;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agentk_fixture::*;
use hippocampus::domain::{
    AGENT_K_MARKER, EnglishCheck, PersonaSection, conversation_id, marker_id, persona_id,
};
use hippocampus::schemas::{MigrationReport, ReadInput, ReadOutput, RecallInput, RememberInput};
use hippocampus::services::migrate::{MigrateError, plan, read_agent_k};
use hippocampus::services::{MemoryService, RecallService, SemanticService};
use hippocampus::storage::Storage;
use hippocampus::storage::blob::{BlobError, BlobStore};
use hippocampus::storage::sqlite::SqliteStorage;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;

struct Target {
    _dir: TempDir,
    storage: Arc<SqliteStorage>,
    memory: MemoryService,
    raw: SqlitePool,
}

async fn target() -> Target {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("h.db");
    let storage = Arc::new(SqliteStorage::open(&db).await.unwrap());
    let dynamic: Arc<dyn Storage> = storage.clone();
    let memory = MemoryService::open(dynamic, Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    Target {
        _dir: dir,
        storage,
        memory,
        raw,
    }
}

async fn source() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = build(dir.path()).await;
    (dir, path)
}

fn sha(path: &Path) -> Vec<u8> {
    Sha256::digest(std::fs::read(path).unwrap()).to_vec()
}

fn store(t: &Target) -> BlobStore {
    BlobStore::new(t._dir.path().join("blobs"))
}

async fn migrate(t: &Target, src: &Path) -> Result<MigrationReport, MigrateError> {
    let p = plan(read_agent_k(src).await?, &EnglishCheck::new())?;
    t.memory.migrate_agent_k(p, &store(t)).await
}

async fn count(pool: &SqlitePool, table: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn scalar_i64(pool: &SqlitePool, sql: impl sqlx::SqlSafeStr) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn scalar_str(pool: &SqlitePool, sql: impl sqlx::SqlSafeStr) -> String {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

const TABLES: [&str; 13] = [
    "nodes",
    "node_aliases",
    "edges",
    "documents",
    "node_documents",
    "originals",
    "persona",
    "conversations",
    "blobs",
    "attachments",
    "changes",
    "node_fts",
    "doc_fts",
];

async fn assert_empty(pool: &SqlitePool) {
    for table in &TABLES {
        assert_eq!(count(pool, table).await, 0, "{table}");
    }
}

fn remember_input() -> RememberInput {
    serde_json::from_value(serde_json::json!({
        "text": "A later note written after the migration finished.",
    }))
    .unwrap()
}

#[tokio::test]
async fn full_run_writes_planned_counts_and_changes() {
    let (_s, src) = source().await;
    let before = sha(&src);
    let t = target().await;
    let report = migrate(&t, &src).await.unwrap();
    assert_eq!(sha(&src), before);
    assert!(!report.dry_run);
    let w = report.written.unwrap();
    let got = [
        w.nodes,
        w.node_aliases,
        w.edges,
        w.documents,
        w.node_documents,
        w.originals,
        w.persona,
        w.conversations,
        w.blobs,
        w.attachments,
        w.changes,
    ];
    assert_eq!(got, [9, 5, 6, 7, 8, 9, 6, 3, 5, 4, 63]);
    for (table, n) in TABLES.iter().zip(got) {
        if !table.ends_with("fts") {
            assert_eq!(count(&t.raw, table).await, n as i64, "{table}");
        }
    }
    assert_eq!(count(&t.raw, "node_fts").await, 9);
    assert_eq!(count(&t.raw, "doc_fts").await, 7);

    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT entity, op, count(*) FROM changes GROUP BY entity, op ORDER BY entity, op",
    )
    .fetch_all(&t.raw)
    .await
    .unwrap();
    let hist: Vec<(&str, &str, i64)> = rows
        .iter()
        .map(|(e, o, n)| (e.as_str(), o.as_str(), *n))
        .collect();
    assert_eq!(
        hist,
        [
            ("attachment", "add", 4),
            ("blob", "create", 5),
            ("conversation", "set", 3),
            ("document", "create", 7),
            ("edge", "create", 6),
            ("marker", "set", 1),
            ("node", "add_alias", 5),
            ("node", "create", 9),
            ("node_document", "add", 8),
            ("original", "set", 9),
            ("persona", "set", 6),
        ]
    );
}

#[tokio::test]
async fn hlcs_source_times_and_marker() {
    let (_s, src) = source().await;
    let t = target().await;
    migrate(&t, &src).await.unwrap();

    let hlcs: Vec<String> = sqlx::query_scalar("SELECT hlc FROM changes ORDER BY seq")
        .fetch_all(&t.raw)
        .await
        .unwrap();
    assert!(hlcs.windows(2).all(|w| w[0] < w[1]));
    t.memory.remember(remember_input(), "test").await.unwrap();
    let last = scalar_str(&t.raw, "SELECT hlc FROM changes ORDER BY seq DESC LIMIT 1").await;
    assert!(last > *hlcs.last().unwrap());

    assert_eq!(
        scalar_i64(
            &t.raw,
            "SELECT created_at FROM nodes WHERE name = 'Lior Brandt'"
        )
        .await,
        node_ms(1)
    );
    assert_eq!(
        scalar_i64(
            &t.raw,
            "SELECT created_at FROM documents WHERE text LIKE 'Fui a dar%'"
        )
        .await,
        doc_ms(1)
    );
    assert_eq!(
        scalar_i64(
            &t.raw,
            "SELECT created_at FROM edges WHERE length(note) >= 600"
        )
        .await,
        edge_ms(6)
    );

    let persona: Vec<(String, String)> = sqlx::query_as("SELECT key, updated_hlc FROM persona")
        .fetch_all(&t.raw)
        .await
        .unwrap();
    assert_eq!(persona.len(), 6);
    for (key, hlc) in persona {
        let id = persona_id(key.parse::<PersonaSection>().unwrap());
        let change: String = sqlx::query_scalar("SELECT hlc FROM changes WHERE entity_id = ?1")
            .bind(id)
            .fetch_one(&t.raw)
            .await
            .unwrap();
        assert_eq!(hlc, change, "{key}");
    }

    let (entity_id, payload): (Vec<u8>, String) =
        sqlx::query_as("SELECT entity_id, payload FROM changes WHERE entity = 'marker'")
            .fetch_one(&t.raw)
            .await
            .unwrap();
    assert_eq!(entity_id, marker_id(AGENT_K_MARKER).as_bytes());
    let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(payload["name"], AGENT_K_MARKER);
    assert_eq!(payload["source_sha256"].as_str().unwrap().len(), 64);
    assert_eq!(payload.as_object().unwrap().len(), 3);
}

#[tokio::test]
async fn agent_exemptions_apply_to_migrated_data() {
    let (_s, src) = source().await;
    let t = target().await;
    migrate(&t, &src).await.unwrap();
    assert_eq!(
        scalar_i64(
            &t.raw,
            "SELECT length(summary) FROM nodes WHERE name = 'Slow mornings'"
        )
        .await,
        2500
    );
    assert_eq!(
        scalar_i64(&t.raw, "SELECT max(length(note)) FROM edges").await,
        600
    );
    assert_eq!(
        scalar_i64(
            &t.raw,
            "SELECT length(content) FROM persona WHERE key = 'identity'"
        )
        .await,
        1700
    );
    assert_eq!(
        count_where(&t.raw, "node_aliases", "alias = 'mañanas lentas'").await,
        1
    );
    assert_eq!(
        count_where(
            &t.raw,
            "documents",
            "text LIKE 'Fui a dar%' AND lang = 'es'"
        )
        .await,
        1
    );
}

async fn count_where(pool: &SqlitePool, table: &str, cond: &str) -> i64 {
    scalar_i64(
        pool,
        sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table} WHERE {cond}")),
    )
    .await
}

#[tokio::test]
async fn second_run_is_refused() {
    let (_s, src) = source().await;
    let t = target().await;
    migrate(&t, &src).await.unwrap();
    let changes = count(&t.raw, "changes").await;
    let err = migrate(&t, &src).await.unwrap_err();
    assert!(matches!(err, MigrateError::AlreadyMigrated), "{err:?}");
    assert_eq!(count(&t.raw, "changes").await, changes);
}

#[tokio::test]
async fn non_empty_target_is_refused() {
    let (_s, src) = source().await;
    let t = target().await;
    t.memory.remember(remember_input(), "test").await.unwrap();
    let before = count(&t.raw, "changes").await;
    let err = migrate(&t, &src).await.unwrap_err();
    assert!(matches!(err, MigrateError::TargetNotEmpty), "{err:?}");
    assert_eq!(count(&t.raw, "changes").await, before);
    assert_eq!(count(&t.raw, "originals").await, 0);
}

#[tokio::test]
async fn count_mismatch_leaves_target_unchanged() {
    let (_s, src) = source().await;
    let before = sha(&src);
    let t = target().await;
    sqlx::query(
        "CREATE TRIGGER t AFTER INSERT ON node_aliases WHEN new.alias = 'Mari' BEGIN \
         DELETE FROM node_aliases WHERE node_id = new.node_id AND alias_norm = new.alias_norm; END",
    )
    .execute(&t.raw)
    .await
    .unwrap();
    let generation = t.storage.commit_generation();
    match migrate(&t, &src).await.unwrap_err() {
        MigrateError::CountMismatch {
            entity,
            expected,
            actual,
        } => assert_eq!((entity, expected, actual), ("node_aliases", 5, 4)),
        other => panic!("expected CountMismatch, got {other:?}"),
    }
    assert_empty(&t.raw).await;
    assert_eq!(t.storage.commit_generation(), generation);
    assert_eq!(sha(&src), before);
}

#[tokio::test]
async fn recall_brief_read_and_embed_sources_see_migrated_rows() {
    let (_s, src) = source().await;
    let t = target().await;
    migrate(&t, &src).await.unwrap();
    let dynamic: Arc<dyn Storage> = t.storage.clone();
    let recall = RecallService::open(dynamic, Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let ask = |query: &str| RecallInput {
        query: query.to_owned(),
        focus: vec![],
        max_chars: None,
    };

    let out = recall.recall(ask("sobremesa larga")).await.unwrap();
    assert!(out.nodes.iter().any(|n| n.name == "Sobremesa"));

    let out = recall.recall(ask("paseo junto al mar")).await.unwrap();
    let doc = out
        .docs
        .iter()
        .find(|d| d.text.contains("Fui a dar un paseo lento"))
        .expect("doc 1 recalled");

    let brief = t.memory.brief().await.unwrap();
    let profile = brief.profile.unwrap();
    assert!(profile.contains("Name: Lior Brandt") && profile.contains("Talk to me"));
    assert_eq!(brief.sections.len(), 5);
    assert!(brief.sections.iter().all(|s| s.content.is_some()));
    assert!(brief.terms.iter().any(|term| term.name == "Sobremesa"));

    let read = t
        .memory
        .read(ReadInput {
            handle: doc.handle.clone(),
            offset: None,
        })
        .await
        .unwrap();
    match read {
        ReadOutput::Document(page) => {
            assert_eq!(page.lang.as_str(), "es");
            assert!(page.text.contains("Fui a dar un paseo lento junto al mar."));
        }
        other => panic!("expected document, got {other:?}"),
    }

    let sources = t.storage.embed_sources().await.unwrap();
    assert_eq!((sources.nodes.len(), sources.docs.len()), (9, 7));
}

#[tokio::test]
async fn change_payloads_carry_source_created_at() {
    let (_s, src) = source().await;
    let t = target().await;
    migrate(&t, &src).await.unwrap();
    for (entity, table, expected) in [
        ("node", "nodes", 9),
        ("document", "documents", 7),
        ("edge", "edges", 6),
    ] {
        let rows: Vec<(String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT c.payload, t.created_at FROM changes c JOIN {table} t ON t.id = c.entity_id \
             WHERE c.entity = '{entity}' AND c.op = 'create'"
        )))
        .fetch_all(&t.raw)
        .await
        .unwrap();
        assert_eq!(rows.len(), expected, "{entity}");
        for (payload, stored) in rows {
            let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
            assert_eq!(payload["created_at"].as_i64(), Some(stored), "{entity}");
            assert!(stored > 1_000_000_000_000, "{entity}: {stored}");
        }
    }
}

type ConvRow = (String, String, String, Option<i64>, Option<i64>, i64);

fn blob_files(store: &BlobStore) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(store.root())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn blob_rows_files_and_log_order() {
    let (_s, src) = source().await;
    let t = target().await;
    let report = migrate(&t, &src).await.unwrap();
    let files = report.blob_files.unwrap();
    assert_eq!((files.written, files.existing), (5, 0));

    let st = store(&t);
    let mut expected: Vec<String> = BLOBS.iter().map(|b| blob_sha(b.0)).collect();
    expected.sort();
    assert_eq!(blob_files(&st), expected);
    for (name, _, _, bytes) in BLOBS {
        let path = st.path(&blob_sha(name)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(st.root()), 0o700);
        }
    }

    let marker_seq = scalar_i64(&t.raw, "SELECT seq FROM changes WHERE entity = 'marker'").await;
    assert_eq!(
        marker_seq,
        scalar_i64(&t.raw, "SELECT max(seq) FROM changes").await
    );
    let last_blob = scalar_i64(&t.raw, "SELECT max(seq) FROM changes WHERE entity = 'blob'").await;
    let first_ref = scalar_i64(
        &t.raw,
        "SELECT min(seq) FROM changes WHERE entity IN ('attachment', 'conversation')",
    )
    .await;
    assert!(last_blob < first_ref);

    for (_, _, _, bytes) in BLOBS {
        let needle = std::str::from_utf8(&bytes[..14]).unwrap();
        assert_eq!(
            count_where(&t.raw, "changes", &format!("payload LIKE '%{needle}%'")).await,
            0
        );
    }
    assert_eq!(
        count_where(&t.raw, "blobs", "created_at > 1000000000000").await,
        5
    );
    assert_eq!(
        count_where(&t.raw, "attachments", "created_at > 1000000000000").await,
        4
    );
    assert_eq!(
        scalar_i64(&t.raw, "SELECT sum(size) FROM blobs").await as u64,
        blob_bytes()
    );
}

#[tokio::test]
async fn conversation_rows_match_plan_and_stay_out_of_recall() {
    let (_s, src) = source().await;
    let t = target().await;
    migrate(&t, &src).await.unwrap();
    let rows: Vec<ConvRow> = sqlx::query_as(
        "SELECT client, external_id, text, started_at, ended_at, created_at \
         FROM conversations ORDER BY created_at",
    )
    .fetch_all(&t.raw)
    .await
    .unwrap();
    assert_eq!(rows.len(), 3);
    for (i, (client, external, text, started, ended, created)) in rows.iter().enumerate() {
        assert_eq!(external, CONV_EXTERNAL[i]);
        assert_eq!(text, CONV_TEXT[i]);
        assert_eq!((*started, *ended), CONV_TIMES[i]);
        assert!(*created > 1_000_000_000_000);
        let id: Vec<u8> = sqlx::query_scalar("SELECT id FROM conversations WHERE external_id = ?1")
            .bind(external)
            .fetch_one(&t.raw)
            .await
            .unwrap();
        assert_eq!(id, conversation_id(client, external).as_bytes());
    }
    assert!(rows[0].2.contains('\r'));

    let dynamic: Arc<dyn Storage> = t.storage.clone();
    let recall = RecallService::open(dynamic, Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let out = recall
        .recall(RecallInput {
            query: "zorblax celadon".to_owned(),
            focus: vec![],
            max_chars: None,
        })
        .await
        .unwrap();
    assert!(out.nodes.is_empty() && out.docs.is_empty(), "{out:?}");
    let terms = ["zorblax".to_owned()];
    assert!(
        t.storage
            .fts_documents(&terms, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(t.storage.fts_nodes(&terms, 10).await.unwrap().is_empty());
    let sources = t.storage.embed_sources().await.unwrap();
    assert_eq!((sources.nodes.len(), sources.docs.len()), (9, 7));
    let brief = format!("{:?}", t.memory.brief().await.unwrap());
    assert!(!brief.contains("zorblax") && !brief.contains("Glaze notes"));
}

#[tokio::test]
async fn rollback_keeps_blob_files_and_rerun_reuses_them() {
    let (_s, src) = source().await;
    let t = target().await;
    sqlx::query(
        "CREATE TRIGGER t AFTER INSERT ON attachments WHEN new.caption = 'Same photo' BEGIN \
         DELETE FROM attachments WHERE owner_id = new.owner_id AND blob_sha256 = new.blob_sha256; END",
    )
    .execute(&t.raw)
    .await
    .unwrap();
    match migrate(&t, &src).await.unwrap_err() {
        MigrateError::CountMismatch {
            entity,
            expected,
            actual,
        } => assert_eq!((entity, expected, actual), ("attachments", 4, 3)),
        other => panic!("expected CountMismatch, got {other:?}"),
    }
    assert_empty(&t.raw).await;
    assert_eq!(blob_files(&store(&t)).len(), 5);

    sqlx::query("DROP TRIGGER t").execute(&t.raw).await.unwrap();
    let report = migrate(&t, &src).await.unwrap();
    let files = report.blob_files.unwrap();
    assert_eq!((files.written, files.existing), (0, 5));
    assert_eq!(count(&t.raw, "changes").await, 63);
}

#[tokio::test]
async fn changed_blob_source_fails_and_leaves_target_empty() {
    let (dir, src) = source().await;
    let t = target().await;
    let p = plan(read_agent_k(&src).await.unwrap(), &EnglishCheck::new()).unwrap();
    let file = blob_file(dir.path(), "raincoat");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[0] ^= 1;
    std::fs::write(&file, bytes).unwrap();
    let err = t.memory.migrate_agent_k(p, &store(&t)).await.unwrap_err();
    assert!(
        matches!(err, MigrateError::Blob(BlobError::HashMismatch)),
        "{err:?}"
    );
    assert_empty(&t.raw).await;
}

#[tokio::test]
async fn second_run_does_not_recreate_blob_dir() {
    let (_s, src) = source().await;
    let t = target().await;
    migrate(&t, &src).await.unwrap();
    std::fs::remove_dir_all(store(&t).root()).unwrap();
    let err = migrate(&t, &src).await.unwrap_err();
    assert!(matches!(err, MigrateError::AlreadyMigrated), "{err:?}");
    assert!(!store(&t).root().exists());
}

#[tokio::test]
async fn raw_blob_or_conversation_row_blocks_target() {
    for sql in [
        "INSERT INTO blobs (sha256, mime, size, created_at) VALUES (lower(hex(randomblob(32))), 'image/png', 1, 1)",
        "INSERT INTO conversations (id, client, external_id, title, text, created_at) \
         VALUES (randomblob(16), 'c', 'e', 't', 'x', 1)",
    ] {
        let (_s, src) = source().await;
        let t = target().await;
        sqlx::query(sql).execute(&t.raw).await.unwrap();
        let err = migrate(&t, &src).await.unwrap_err();
        assert!(matches!(err, MigrateError::TargetNotEmpty), "{err:?}");
        assert!(!store(&t).root().exists());
    }
}
