use std::path::Path;
use std::time::Duration;

use hippocampus::domain::DocKind;
use hippocampus::domain::change::{NodeCreate, PAYLOAD_V};
use hippocampus::domain::{Change, ChangeRecord, HandleKind, Hlc, NodeType};
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{NewDocument, NewNode, Purge, Storage, StorageError};
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use uuid::Uuid;

fn db_path(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("data").join("h.db")
}

async fn raw(path: &Path) -> SqlitePool {
    let opts = SqliteConnectOptions::new().filename(path).read_only(true);
    SqlitePool::connect_with(opts).await.unwrap()
}

async fn count(pool: &SqlitePool, table: &'static str) -> i64 {
    let sql: &'static str = match table {
        "nodes" => "SELECT count(*) FROM nodes",
        "changes" => "SELECT count(*) FROM changes",
        _ => unreachable!(),
    };
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

fn node(key: &str, t: NodeType, name: &str, norm: &str) -> NewNode {
    NewNode {
        id: Uuid::now_v7(),
        handle_key: key.to_owned(),
        node_type: t,
        name: name.to_owned(),
        name_norm: norm.to_owned(),
        summary: None,
        at_ms: 1_765_000_000_000,
    }
}

async fn put(s: &SqliteStorage, n: &NewNode) {
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_node(n).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn open_creates_db_and_migrates() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let s = SqliteStorage::open(&path).await.unwrap();
    assert!(path.exists());
    assert!(!s.device_id().is_empty());
    assert!(s.last_hlc().await.unwrap().is_none());
    let pool = raw(&path).await;
    let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(mode, "wal");
    let tables: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' \
         AND name IN ('local_meta','nodes','node_aliases','edges','documents','node_documents','changes')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(tables, 7);
}

#[cfg(unix)]
#[tokio::test]
async fn files_are_private_after_write() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let s = SqliteStorage::open(&path).await.unwrap();
    put(
        &s,
        &node("abcdef0000000000", NodeType::Person, "Ana Ruiz", "ana ruiz"),
    )
    .await;
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let with = |suffix: &str| {
        let mut o = path.as_os_str().to_owned();
        o.push(suffix);
        std::path::PathBuf::from(o)
    };
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&with("-wal")), 0o600);
    assert_eq!(mode(&with("-shm")), 0o600);
    assert_eq!(mode(&with(".lock")), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
}

#[cfg(unix)]
#[tokio::test]
async fn existing_db_permissions_are_tightened() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("h.db");
    std::fs::write(&path, b"").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let _s = SqliteStorage::open(&path).await.unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[tokio::test]
async fn second_open_is_locked_until_drop() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let first = SqliteStorage::open(&path).await.unwrap();
    assert!(matches!(
        SqliteStorage::open(&path).await,
        Err(StorageError::Locked { .. })
    ));
    let mut lock_name = path.as_os_str().to_owned();
    lock_name.push(".lock");
    let other = std::fs::OpenOptions::new()
        .write(true)
        .open(&lock_name)
        .unwrap();
    assert!(matches!(
        other.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    drop(other);
    first.close().await;
    drop(first);
    SqliteStorage::open(&path).await.unwrap();
}

#[tokio::test]
async fn device_id_is_stable_across_reopen() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let first = SqliteStorage::open(&path).await.unwrap();
    let id = first.device_id().to_owned();
    first.close().await;
    drop(first);
    let second = SqliteStorage::open(&path).await.unwrap();
    assert_eq!(second.device_id(), id);
    let applied: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(&raw(&path).await)
        .await
        .unwrap();
    assert_eq!(applied, 10);
}

#[tokio::test]
async fn dropped_transaction_rolls_back() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let s = SqliteStorage::open(&path).await.unwrap();
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_node(&node(
        "abcdef0000000000",
        NodeType::Person,
        "Ana Ruiz",
        "ana ruiz",
    ))
    .await
    .unwrap();
    drop(tx);
    let pool = raw(&path).await;
    assert_eq!(count(&pool, "nodes").await, 0);
}

#[tokio::test]
async fn failing_write_leaves_nothing() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let s = SqliteStorage::open(&path).await.unwrap();
    let first = node("abcdef0000000000", NodeType::Person, "Ana Ruiz", "ana ruiz");
    let mut clash = node("abcdef1100000000", NodeType::Person, "Bea Soto", "bea soto");
    clash.id = first.id;
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_node(&first).await.unwrap();
    assert!(tx.insert_node(&clash).await.is_err());
    drop(tx);
    let mut tx = s.begin_write().await.unwrap();
    assert!(tx.nodes_by_prefix("").await.unwrap().is_empty());
    drop(tx);
    assert_eq!(count(&raw(&path).await, "nodes").await, 0);
}

#[tokio::test]
async fn commit_is_visible_on_reader() {
    let dir = TempDir::new().unwrap();
    let s = SqliteStorage::open(&db_path(&dir)).await.unwrap();
    let n = node("abcdef0000000000", NodeType::Person, "Ana Ruiz", "ana ruiz");
    put(&s, &n).await;
    let found = s.nodes_by_prefix("abcdef").await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, n.id);
    assert_eq!(found[0].name, "Ana Ruiz");
    let card = s.node_card(n.id).await.unwrap().unwrap();
    assert_eq!(card.node.node_type, NodeType::Person);
    assert!(card.edges.is_empty() && card.docs.is_empty());
}

#[tokio::test]
async fn writers_are_serialized() {
    let dir = TempDir::new().unwrap();
    let s = std::sync::Arc::new(SqliteStorage::open(&db_path(&dir)).await.unwrap());
    let first = s.begin_write().await.unwrap();
    let s2 = s.clone();
    let second = tokio::spawn(async move { s2.begin_write().await.map(|_| ()) });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!second.is_finished());
    first.commit().await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), second)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn find_by_norm_prefers_name_then_oldest() {
    let dir = TempDir::new().unwrap();
    let s = SqliteStorage::open(&db_path(&dir)).await.unwrap();
    let alias_owner = node("abcdef0000000000", NodeType::Person, "Ana Ruiz", "ana ruiz");
    let by_name_old = node("bbbbbb0000000000", NodeType::Person, "Ani", "ani");
    let by_name_new = node("cccccc0000000000", NodeType::Person, "Ani", "ani");
    let other_type = node("dddddd0000000000", NodeType::Place, "Ani", "ani");
    let mut tx = s.begin_write().await.unwrap();
    for n in [&alias_owner, &by_name_old, &by_name_new, &other_type] {
        tx.insert_node(n).await.unwrap();
    }
    assert!(
        tx.insert_alias(alias_owner.id, "Ani", "ani", 1)
            .await
            .unwrap()
    );
    assert!(
        !tx.insert_alias(alias_owner.id, "Ani", "ani", 2)
            .await
            .unwrap()
    );
    let hit = tx
        .find_by_norm(NodeType::Person, "ani")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hit.id, by_name_old.id);
    let alias_hit = tx
        .find_by_norm(NodeType::Person, "ana ruiz")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(alias_hit.id, alias_owner.id);
    assert!(
        tx.find_by_norm(NodeType::Goal, "ani")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(tx.alias_norms(alias_owner.id).await.unwrap(), ["ani"]);
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn prefix_and_shortest_handles() {
    let dir = TempDir::new().unwrap();
    let s = SqliteStorage::open(&db_path(&dir)).await.unwrap();
    put(
        &s,
        &node("abcdef0000000000", NodeType::Person, "Ana Ruiz", "ana ruiz"),
    )
    .await;
    put(
        &s,
        &node("abcdef1100000000", NodeType::Person, "Bea Soto", "bea soto"),
    )
    .await;
    assert_eq!(s.nodes_by_prefix("abcdef").await.unwrap().len(), 2);
    assert_eq!(s.nodes_by_prefix("abcdef0").await.unwrap().len(), 1);
    assert!(s.nodes_by_prefix("zzzzzz").await.unwrap().is_empty());
    let keys = vec!["abcdef0000000000".to_owned(), "abcdef1100000000".to_owned()];
    assert_eq!(
        s.shortest_handles(HandleKind::Node, &keys).await.unwrap(),
        ["n:abcdef0", "n:abcdef1"]
    );
}

#[tokio::test]
async fn append_change_round_trips_and_last_hlc_is_max() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let s = SqliteStorage::open(&path).await.unwrap();
    let node_id = Uuid::now_v7();
    let record = |hlc: Hlc| ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: "dev-a".to_owned(),
        hlc,
        change: Change::NodeCreate(
            node_id,
            NodeCreate {
                v: PAYLOAD_V,
                node_type: NodeType::Person,
                name: "Ana Ruiz".to_owned(),
                summary: None,
                created_at: 5,
            },
        ),
    };
    let mut tx = s.begin_write().await.unwrap();
    tx.append_change(&record(Hlc {
        ms: 2000,
        counter: 1,
    }))
    .await
    .unwrap();
    tx.append_change(&record(Hlc {
        ms: 2000,
        counter: 10,
    }))
    .await
    .unwrap();
    tx.append_change(&record(Hlc {
        ms: 1999,
        counter: 65535,
    }))
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        s.last_hlc().await.unwrap(),
        Some(Hlc {
            ms: 2000,
            counter: 10
        })
    );
    let row = sqlx::query("SELECT device_id, hlc, entity, entity_id, op, payload, pushed FROM changes ORDER BY seq LIMIT 1")
        .fetch_one(&raw(&path).await)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("device_id"), "dev-a");
    assert_eq!(row.get::<String, _>("hlc"), "0000000002000.00001");
    assert_eq!(row.get::<String, _>("entity"), "node");
    assert_eq!(row.get::<Uuid, _>("entity_id"), node_id);
    assert_eq!(row.get::<String, _>("op"), "create");
    assert_eq!(row.get::<i64, _>("pushed"), 0);
    let payload: serde_json::Value =
        serde_json::from_str(&row.get::<String, _>("payload")).unwrap();
    assert_eq!(payload["name"], "Ana Ruiz");
}

const CANARY: &str = "zqxkanarywombat";

fn canary_hits(path: &Path) -> usize {
    let bytes = std::fs::read(path).unwrap_or_default().to_ascii_lowercase();
    bytes
        .windows(CANARY.len())
        .filter(|w| *w == CANARY.as_bytes())
        .count()
}

fn canary_hits_in_db_and_wal(path: &Path) -> (usize, usize) {
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    (canary_hits(path), canary_hits(Path::new(&wal)))
}

async fn seed_canary(s: &SqliteStorage) -> (Uuid, Uuid) {
    let n = node("aaaa", NodeType::Person, &format!("Ana {CANARY}"), "ana");
    let text = format!("{} {CANARY} {}", "filler ".repeat(700), "tail ".repeat(100));
    let d = NewDocument {
        id: Uuid::now_v7(),
        handle_key: "dddd".into(),
        kind: DocKind::Journal,
        author: hippocampus::domain::Author::User,
        client: "test".into(),
        lang: hippocampus::domain::LangTag::new("en").unwrap(),
        text_hash: hippocampus::domain::text_hash(&text),
        text,
        occurred_at: None,
        at_ms: 1,
    };
    let created = ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: "dev-a".to_owned(),
        hlc: Hlc { ms: 1, counter: 0 },
        change: Change::NodeCreate(
            n.id,
            NodeCreate {
                v: PAYLOAD_V,
                node_type: NodeType::Person,
                name: format!("Ana {CANARY}"),
                summary: None,
                created_at: 1,
            },
        ),
    };
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_node(&n).await.unwrap();
    tx.insert_alias(n.id, &format!("Annie {CANARY}"), "annie", 1)
        .await
        .unwrap();
    tx.set_node_summary(n.id, &format!("first {CANARY}"), 2)
        .await
        .unwrap();
    tx.insert_document(&d).await.unwrap();
    tx.append_change(&created).await.unwrap();
    tx.commit().await.unwrap();
    let mut tx = s.begin_write().await.unwrap();
    tx.set_node_summary(n.id, &format!("second {CANARY}"), 3)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    (n.id, d.id)
}

#[tokio::test]
async fn purge_leaves_no_bytes() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let s = SqliteStorage::open(&path).await.unwrap();
    let (n, d) = seed_canary(&s).await;
    let (db, wal) = canary_hits_in_db_and_wal(&path);
    assert!(db + wal > 0, "control: canary must be on disk before purge");

    let mut tx = s.begin_write().await.unwrap();
    tx.delete_node(n).await.unwrap();
    tx.delete_document(d).await.unwrap();
    tx.scrub_changes(n).await.unwrap();
    tx.request_purge().await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(s.purge_disk().await.unwrap(), Purge::Done);
    assert_eq!(canary_hits_in_db_and_wal(&path), (0, 0));
}

#[tokio::test]
async fn purge_busy_keeps_flag() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    let s = SqliteStorage::open(&path).await.unwrap();
    seed_canary(&s).await;
    let mut tx = s.begin_write().await.unwrap();
    tx.request_purge().await.unwrap();
    tx.commit().await.unwrap();

    let reader = raw(&path).await;
    let mut conn = reader.acquire().await.unwrap();
    sqlx::query("BEGIN").execute(&mut *conn).await.unwrap();
    let _: i64 = sqlx::query_scalar("SELECT count(*) FROM nodes")
        .fetch_one(&mut *conn)
        .await
        .unwrap();

    assert_eq!(s.purge_disk().await.unwrap(), Purge::Busy);
    assert!(s.purge_pending().await.unwrap());
    sqlx::query("COMMIT").execute(&mut *conn).await.unwrap();
    drop(conn);
    assert_eq!(s.purge_disk().await.unwrap(), Purge::Done);
    assert!(!s.purge_pending().await.unwrap());
}

async fn tables(path: &Path) -> (String, i64, i64) {
    let pool = raw(path).await;
    let check = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .unwrap();
    (
        check,
        count(&pool, "nodes").await,
        count(&pool, "changes").await,
    )
}

async fn seeded(path: &Path) -> SqliteStorage {
    let s = SqliteStorage::open(path).await.unwrap();
    put(&s, &node("aaaa", NodeType::Person, "Ivo Lind", "ivo lind")).await;
    put(&s, &node("bbbb", NodeType::Theme, "Pottery", "pottery")).await;
    s
}

#[cfg(unix)]
#[tokio::test]
async fn vacuum_into_is_0600_and_consistent() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let (src, dst) = (db_path(&dir), dir.path().join("copy.db"));
    seeded(&src).await;
    SqliteStorage::vacuum_into(&src, &dst).await.unwrap();
    let mode = std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let (check, nodes, _) = tables(&dst).await;
    assert_eq!((check.as_str(), nodes), ("ok", 2));
    assert_eq!(tables(&dst).await, tables(&src).await);
}

#[tokio::test]
async fn vacuum_into_refuses_existing() {
    let dir = TempDir::new().unwrap();
    let (src, dst) = (db_path(&dir), dir.path().join("copy.db"));
    seeded(&src).await;
    std::fs::write(&dst, b"keep me").unwrap();
    let err = SqliteStorage::vacuum_into(&src, &dst).await.unwrap_err();
    assert!(err.to_string().contains("exists; choose another path"));
    assert_eq!(std::fs::read(&dst).unwrap(), b"keep me");
}

#[tokio::test]
async fn vacuum_into_while_locked_by_open() {
    let dir = TempDir::new().unwrap();
    let (src, dst) = (db_path(&dir), dir.path().join("copy.db"));
    let held = seeded(&src).await;
    SqliteStorage::vacuum_into(&src, &dst).await.unwrap();
    assert_eq!(tables(&dst).await.1, 2);
    drop(held);
}

#[tokio::test]
async fn vacuum_into_removes_dst_on_error() {
    let dir = TempDir::new().unwrap();
    let (src, dst) = (dir.path().join("missing.db"), dir.path().join("copy.db"));
    assert!(SqliteStorage::vacuum_into(&src, &dst).await.is_err());
    assert!(!dst.exists());
}
