use std::path::Path;

use hippocampus::domain::{Author, DocKind, LangTag, NodeType};
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{NewDocument, NewEdge, NewNode, Storage};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use uuid::Uuid;

fn db_path(dir: &TempDir) -> std::path::PathBuf {
    dir.path().join("h.db")
}

async fn raw(path: &Path) -> SqlitePool {
    let opts = SqliteConnectOptions::new().filename(path);
    SqlitePool::connect_with(opts).await.unwrap()
}

fn new_node(key: &str, name: &str, summary: Option<&str>) -> NewNode {
    NewNode {
        id: Uuid::now_v7(),
        handle_key: key.to_owned(),
        node_type: NodeType::Person,
        name: name.to_owned(),
        name_norm: name.to_lowercase(),
        summary: summary.map(str::to_owned),
        at_ms: 1_765_000_000_000,
    }
}

fn new_doc(key: &str, text: &str) -> NewDocument {
    NewDocument {
        id: Uuid::now_v7(),
        handle_key: key.to_owned(),
        kind: DocKind::Journal,
        author: Author::User,
        client: "test".to_owned(),
        lang: LangTag::new("en").unwrap(),
        text: text.to_owned(),
        text_hash: format!("hash-{key}"),
        occurred_at: None,
        at_ms: 1_765_000_000_000,
    }
}

async fn put_node(s: &SqliteStorage, n: &NewNode) {
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_node(n).await.unwrap();
    tx.commit().await.unwrap();
}

async fn put_doc(s: &SqliteStorage, d: &NewDocument) {
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_document(d).await.unwrap();
    tx.commit().await.unwrap();
}

async fn put_alias(s: &SqliteStorage, id: Uuid, alias: &str) {
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_alias(id, alias, &alias.to_lowercase(), 1)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

fn terms(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

async fn open() -> (TempDir, SqliteStorage) {
    let dir = TempDir::new().unwrap();
    let s = SqliteStorage::open(&db_path(&dir)).await.unwrap();
    (dir, s)
}

#[tokio::test]
async fn node_found_by_name_alias_and_summary_update() {
    let (dir, s) = open().await;
    let n = new_node("aaaa", "Ana Ruiz", Some("loves kilns"));
    put_node(&s, &n).await;
    assert_eq!(s.fts_nodes(&terms(&["ruiz"]), 10).await.unwrap(), [n.id]);
    assert_eq!(s.fts_nodes(&terms(&["kilns"]), 10).await.unwrap(), [n.id]);

    put_alias(&s, n.id, "Ceramica").await;
    assert_eq!(
        s.fts_nodes(&terms(&["ceramica"]), 10).await.unwrap(),
        [n.id]
    );
    let w = raw(&db_path(&dir)).await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM node_fts")
        .fetch_one(&w)
        .await
        .unwrap();
    assert_eq!(rows, 1);

    sqlx::query("UPDATE nodes SET summary = 'adores glazes' WHERE id = ?1")
        .bind(n.id)
        .execute(&w)
        .await
        .unwrap();
    assert!(
        s.fts_nodes(&terms(&["kilns"]), 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(s.fts_nodes(&terms(&["glazes"]), 10).await.unwrap(), [n.id]);
    assert_eq!(
        s.fts_nodes(&terms(&["ceramica"]), 10).await.unwrap(),
        [n.id]
    );
}

#[tokio::test]
async fn dropped_write_leaves_fts_untouched() {
    let (_dir, s) = open().await;
    let n = new_node("aaaa", "Ghost Writer", None);
    let d = new_doc("dddd", "phantom words");
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_node(&n).await.unwrap();
    tx.insert_document(&d).await.unwrap();
    drop(tx);
    assert!(
        s.fts_nodes(&terms(&["ghost"]), 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        s.fts_documents(&terms(&["phantom"]), 10)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn tombstones_remove_fts_rows() {
    let (dir, s) = open().await;
    let n = new_node("aaaa", "Bea Soto", None);
    let d = new_doc("dddd", "pottery notes");
    put_node(&s, &n).await;
    put_doc(&s, &d).await;
    let w = raw(&db_path(&dir)).await;
    sqlx::query("UPDATE nodes SET deleted_at = 5 WHERE id = ?1")
        .bind(n.id)
        .execute(&w)
        .await
        .unwrap();
    sqlx::query("UPDATE documents SET deleted_at = 5 WHERE id = ?1")
        .bind(d.id)
        .execute(&w)
        .await
        .unwrap();
    assert!(s.fts_nodes(&terms(&["soto"]), 10).await.unwrap().is_empty());
    assert!(
        s.fts_documents(&terms(&["pottery"]), 10)
            .await
            .unwrap()
            .is_empty()
    );
    for sql in [
        "SELECT count(*) FROM node_fts",
        "SELECT count(*) FROM doc_fts",
    ] {
        let rows: i64 = sqlx::query_scalar(sql).fetch_one(&w).await.unwrap();
        assert_eq!(rows, 0);
    }
}

#[tokio::test]
async fn diacritics_fold_both_ways() {
    let (_dir, s) = open().await;
    let n = new_node("aaaa", "Ánxiety Muñoz", None);
    let d = new_doc("dddd", "Café con leche");
    put_node(&s, &n).await;
    put_doc(&s, &d).await;
    assert_eq!(s.fts_nodes(&terms(&["munoz"]), 10).await.unwrap(), [n.id]);
    assert_eq!(s.fts_nodes(&terms(&["anxiety"]), 10).await.unwrap(), [n.id]);
    assert_eq!(
        s.fts_documents(&terms(&["cafe"]), 10).await.unwrap(),
        [d.id]
    );
}

#[tokio::test]
async fn bm25_orders_name_then_alias_then_summary() {
    let (_dir, s) = open().await;
    let by_summary = new_node("ssss", "Plain One", Some("works with zorro daily"));
    let by_alias = new_node("aaaa", "Plain Two", None);
    let by_name = new_node("nnnn", "Zorro Vega", None);
    for n in [&by_summary, &by_alias, &by_name] {
        put_node(&s, n).await;
    }
    put_alias(&s, by_alias.id, "Zorro").await;
    let got = s.fts_nodes(&terms(&["zorro"]), 10).await.unwrap();
    assert_eq!(got, [by_name.id, by_alias.id, by_summary.id]);
}

#[tokio::test]
async fn hostile_terms_do_not_error() {
    let (_dir, s) = open().await;
    put_node(&s, &new_node("aaaa", "Ana Ruiz", None)).await;
    put_doc(&s, &new_doc("dddd", "plain text")).await;
    let hostile = terms(&["not", "near", "a\"b", "col", "x*"]);
    s.fts_nodes(&hostile, 10).await.unwrap();
    s.fts_documents(&hostile, 10).await.unwrap();
    s.fts_nodes(&terms(&["AND"]), 10).await.unwrap();
    s.fts_documents(&terms(&["AND", "OR", "NOT"]), 10)
        .await
        .unwrap();
    assert!(s.fts_nodes(&[], 50).await.unwrap().is_empty());
    assert!(s.fts_documents(&[], 50).await.unwrap().is_empty());
}

#[tokio::test]
async fn backfill_indexes_rows_written_before_migration() {
    let dir = TempDir::new().unwrap();
    let path = db_path(&dir);
    std::fs::File::create(&path).unwrap();
    let pool = raw(&path).await;
    sqlx::migrate!("./src/storage/sqlite/migrations")
        .run_to(1, &pool)
        .await
        .unwrap();
    let (n, d) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query(
        "INSERT INTO nodes (id, handle, type, name, name_norm, summary, created_at, updated_at) \
         VALUES (?1, 'aaaa', 'Person', 'Old Entry', 'old entry', NULL, 0, 0)",
    )
    .bind(n)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO node_aliases VALUES (?1, 'veteran', 'Veteran', 0)")
        .bind(n)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO documents (id, handle, kind, author, client, lang, text, text_hash, created_at) \
         VALUES (?1, 'dddd', 'journal', 'user', 't', 'en', 'ancient scroll', 'x', 0)",
    )
    .bind(d)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let s = SqliteStorage::open(&path).await.unwrap();
    assert_eq!(s.fts_nodes(&terms(&["entry"]), 10).await.unwrap(), [n]);
    assert_eq!(s.fts_nodes(&terms(&["veteran"]), 10).await.unwrap(), [n]);
    assert_eq!(s.fts_documents(&terms(&["scroll"]), 10).await.unwrap(), [d]);
}

#[tokio::test]
async fn generation_bumps_only_on_commit() {
    let (_dir, s) = open().await;
    let g0 = s.commit_generation();
    put_node(&s, &new_node("aaaa", "Ana Ruiz", None)).await;
    assert_eq!(s.commit_generation(), g0 + 1);
    put_doc(&s, &new_doc("dddd", "text")).await;
    assert_eq!(s.commit_generation(), g0 + 2);
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_node(&new_node("bbbb", "Bea Soto", None))
        .await
        .unwrap();
    drop(tx);
    assert_eq!(s.commit_generation(), g0 + 2);
}

#[tokio::test]
async fn snapshot_holds_live_rows_only() {
    let (dir, s) = open().await;
    let (ana, bea, gone) = (
        new_node("aaaa", "Ana Ruiz", None),
        new_node("bbbb", "Bea Soto", None),
        new_node("cccc", "Gone Person", None),
    );
    let (live_doc, dead_doc) = (new_doc("dddd", "alive"), new_doc("eeee", "dead"));
    let mut tx = s.begin_write().await.unwrap();
    for n in [&ana, &bea, &gone] {
        tx.insert_node(n).await.unwrap();
    }
    tx.insert_alias(ana.id, "Anita", "anita", 1).await.unwrap();
    tx.insert_alias(gone.id, "Ghosty", "ghosty", 1)
        .await
        .unwrap();
    tx.insert_document(&live_doc).await.unwrap();
    tx.insert_document(&dead_doc).await.unwrap();
    for (src, dst) in [(ana.id, bea.id), (ana.id, gone.id)] {
        let e = NewEdge {
            id: Uuid::now_v7(),
            src,
            dst,
            edge_type: "knows".to_owned(),
            note: None,
            source_doc_id: None,
            at_ms: 1,
        };
        tx.insert_edge(&e).await.unwrap();
    }
    for (n, d) in [
        (ana.id, live_doc.id),
        (bea.id, dead_doc.id),
        (gone.id, live_doc.id),
    ] {
        tx.link_node_document(n, d, 1).await.unwrap();
    }
    tx.commit().await.unwrap();

    let w = raw(&db_path(&dir)).await;
    sqlx::query("UPDATE nodes SET deleted_at = 9 WHERE id = ?1")
        .bind(gone.id)
        .execute(&w)
        .await
        .unwrap();
    sqlx::query("UPDATE documents SET deleted_at = 9 WHERE id = ?1")
        .bind(dead_doc.id)
        .execute(&w)
        .await
        .unwrap();

    let snap = s.recall_snapshot().await.unwrap();
    let mut ids: Vec<_> = snap.nodes.iter().map(|n| n.id).collect();
    ids.sort();
    let mut want = vec![ana.id, bea.id];
    want.sort();
    assert_eq!(ids, want);
    let mut norms: Vec<_> = snap.norms.iter().map(|r| r.norm.as_str()).collect();
    norms.sort();
    assert_eq!(norms, ["ana ruiz", "anita", "bea soto"]);
    assert_eq!(snap.edges.len(), 1);
    assert_eq!((snap.edges[0].src, snap.edges[0].dst), (ana.id, bea.id));
    assert_eq!(snap.links.len(), 1);
    assert_eq!(
        (snap.links[0].node_id, snap.links[0].doc_id),
        (ana.id, live_doc.id)
    );
    assert_eq!(snap.docs.len(), 1);
    assert_eq!(snap.docs[0].doc.id, live_doc.id);
    assert_eq!(snap.docs[0].created_at, 1_765_000_000_000);
}
