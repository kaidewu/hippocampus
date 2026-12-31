use hippocampus::domain::change::{
    EdgeCreate, EdgeFields, EdgeSet, NodeAddAlias, NodeCreate, NodeFields, NodeSet, PAYLOAD_V,
};
use hippocampus::domain::{
    Change, ChangeRecord, EdgeType, Hlc, NodeType, Redact, RedactTarget, Stamp, StampField,
    StampRule,
};
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{NewNode, NodeKey, Storage, WriteTx};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use uuid::Uuid;

struct Fixture {
    dir: TempDir,
    s: SqliteStorage,
}

async fn open() -> Fixture {
    let dir = TempDir::new().unwrap();
    let s = SqliteStorage::open(&dir.path().join("h.db")).await.unwrap();
    Fixture { dir, s }
}

async fn raw(f: &Fixture) -> SqlitePool {
    let opts = SqliteConnectOptions::new().filename(f.dir.path().join("h.db"));
    SqlitePool::connect_with(opts).await.unwrap()
}

fn uid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn hlc(ms: u64) -> Hlc {
    Hlc { ms, counter: 0 }
}

fn stamp(ms: u64, device: &str) -> Stamp {
    Stamp {
        hlc: hlc(ms),
        device_id: device.to_owned(),
    }
}

fn node(n: u128, handle: &str, name: &str, at_ms: i64) -> NewNode {
    NewNode {
        id: uid(n),
        handle_key: handle.to_owned(),
        node_type: NodeType::Person,
        name: name.to_owned(),
        name_norm: name.to_lowercase(),
        summary: None,
        at_ms,
    }
}

fn record(device: &str, ms: u64, change: Change) -> ChangeRecord {
    ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: device.to_owned(),
        hlc: hlc(ms),
        change,
    }
}

fn create(id: u128, name: &str) -> Change {
    Change::NodeCreate(
        uid(id),
        NodeCreate {
            v: PAYLOAD_V,
            node_type: NodeType::Person,
            name: name.to_owned(),
            summary: Some("invented summary".into()),
            created_at: 1,
        },
    )
}

async fn claim_all(f: &Fixture, steps: &[(StampRule, Stamp, bool)]) {
    let mut tx = f.s.begin_write().await.unwrap();
    for (rule, s, expected) in steps {
        let won = tx
            .claim(uid(1), StampField::Summary, s, *rule)
            .await
            .unwrap();
        assert_eq!(won, *expected, "{rule:?} {s:?}");
    }
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn claim_later_wins_by_hlc_then_device() {
    let f = open().await;
    claim_all(
        &f,
        &[
            (StampRule::Later, stamp(10, "b"), true),
            (StampRule::Later, stamp(9, "z"), false),
            (StampRule::Later, stamp(10, "a"), false),
            (StampRule::Later, stamp(10, "b"), false),
            (StampRule::Later, stamp(10, "c"), true),
            (StampRule::Later, stamp(11, "a"), true),
        ],
    )
    .await;
    let row: (String, String) = sqlx::query_as("SELECT hlc, device_id FROM stamps")
        .fetch_one(&raw(&f).await)
        .await
        .unwrap();
    assert_eq!(row, (hlc(11).encode(), "a".to_owned()));
}

#[tokio::test]
async fn claim_earlier_wins_by_hlc_then_device() {
    let f = open().await;
    claim_all(
        &f,
        &[
            (StampRule::Earlier, stamp(10, "b"), true),
            (StampRule::Earlier, stamp(11, "a"), false),
            (StampRule::Earlier, stamp(10, "c"), false),
            (StampRule::Earlier, stamp(10, "b"), false),
            (StampRule::Earlier, stamp(10, "a"), true),
            (StampRule::Earlier, stamp(9, "z"), true),
        ],
    )
    .await;
    let row: (String, String) = sqlx::query_as("SELECT hlc, device_id FROM stamps")
        .fetch_one(&raw(&f).await)
        .await
        .unwrap();
    assert_eq!(row, (hlc(9).encode(), "z".to_owned()));
}

#[tokio::test]
async fn claim_fields_are_independent() {
    let f = open().await;
    let mut tx = f.s.begin_write().await.unwrap();
    let s = stamp(5, "a");
    assert!(
        tx.claim(uid(1), StampField::Summary, &s, StampRule::Later)
            .await
            .unwrap()
    );
    assert!(
        tx.claim(uid(1), StampField::Note, &s, StampRule::Later)
            .await
            .unwrap()
    );
    assert!(
        tx.claim(uid(2), StampField::Summary, &s, StampRule::Later)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
}

async fn payloads(f: &Fixture) -> Vec<(String, String, String, i64)> {
    sqlx::query_as("SELECT entity, op, payload, pushed FROM changes ORDER BY seq")
        .fetch_all(&raw(f).await)
        .await
        .unwrap()
}

#[tokio::test]
async fn append_applied_dedups_marks_pushed_and_scrubs() {
    let f = open().await;
    let live = record("dev-b", 10, create(1, "Ana"));
    let scrubbed = record("dev-b", 11, create(2, "Ben"));
    let mut tx = f.s.begin_write().await.unwrap();
    assert!(tx.append_applied(&live, false).await.unwrap());
    assert!(!tx.append_applied(&live, false).await.unwrap());
    assert!(tx.append_applied(&scrubbed, true).await.unwrap());
    tx.commit().await.unwrap();
    let rows = payloads(&f).await;
    assert_eq!(rows.len(), 2);
    assert!(rows[0].2.contains("Ana") && rows[0].3 == 1);
    assert_eq!(rows[1].2, "null");
    assert_eq!(
        (rows[1].0.as_str(), rows[1].1.as_str(), rows[1].3),
        ("node", "create", 1)
    );
}

#[tokio::test]
async fn scrub_changes_keeps_the_redact_row() {
    let f = open().await;
    let redact = Change::Redact(
        uid(1),
        Redact {
            v: PAYLOAD_V,
            target: RedactTarget::Node,
        },
    );
    let mut tx = f.s.begin_write().await.unwrap();
    tx.append_applied(&record("d", 1, create(1, "Ana")), false)
        .await
        .unwrap();
    tx.append_applied(&record("d", 2, create(2, "Ben")), false)
        .await
        .unwrap();
    tx.append_applied(&record("d", 3, redact), false)
        .await
        .unwrap();
    assert_eq!(tx.scrub_changes(uid(1)).await.unwrap(), 1);
    tx.commit().await.unwrap();
    let rows = payloads(&f).await;
    assert_eq!(rows[0].2, "null");
    assert!(rows[1].2.contains("Ben"));
    assert_eq!(rows[2].1, "redact");
    assert!(rows[2].2.contains("target"));
}

const OLD_MIGRATIONS: [(&str, &str); 6] = [
    (
        "0001_core.sql",
        include_str!("../../src/storage/sqlite/migrations/0001_core.sql"),
    ),
    (
        "0002_fts.sql",
        include_str!("../../src/storage/sqlite/migrations/0002_fts.sql"),
    ),
    (
        "0003_embeddings.sql",
        include_str!("../../src/storage/sqlite/migrations/0003_embeddings.sql"),
    ),
    (
        "0004_persona.sql",
        include_str!("../../src/storage/sqlite/migrations/0004_persona.sql"),
    ),
    (
        "0005_originals.sql",
        include_str!("../../src/storage/sqlite/migrations/0005_originals.sql"),
    ),
    (
        "0006_archive.sql",
        include_str!("../../src/storage/sqlite/migrations/0006_archive.sql"),
    ),
];

async fn seed_v6(db: &std::path::Path, rows: &[(u128, &str, &str, u64, &str, &str)]) {
    let src = TempDir::new().unwrap();
    for (name, sql) in OLD_MIGRATIONS {
        std::fs::write(src.path().join(name), sql).unwrap();
    }
    let opts = SqliteConnectOptions::new()
        .filename(db)
        .create_if_missing(true);
    let pool = SqlitePool::connect_with(opts).await.unwrap();
    sqlx::migrate::Migrator::new(src.path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    for (id, entity, op, ms, device, payload) in rows {
        sqlx::query(
            "INSERT INTO changes (change_id, device_id, hlc, entity, entity_id, op, payload) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(Uuid::now_v7())
        .bind(device)
        .bind(hlc(*ms).encode())
        .bind(entity)
        .bind(uid(*id))
        .bind(op)
        .bind(payload)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool.close().await;
}

#[tokio::test]
async fn migration_backfills_stamps_from_the_log() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("h.db");
    let rows = [
        (1, "node", "create", 10, "a", r#"{"v":1,"summary":"first"}"#),
        (
            1,
            "node",
            "update",
            30,
            "b",
            r#"{"v":1,"set":{"summary":"later"}}"#,
        ),
        (
            1,
            "node",
            "update",
            20,
            "c",
            r#"{"v":1,"set":{"summary":"older"}}"#,
        ),
        (2, "node", "create", 11, "a", r#"{"v":1,"summary":null}"#),
        (3, "edge", "create", 40, "a", r#"{"v":1,"note":"n1"}"#),
        (3, "edge", "create", 35, "b", r#"{"v":1,"note":null}"#),
        (
            3,
            "edge",
            "update",
            50,
            "a",
            r#"{"v":1,"set":{"note":"n2"}}"#,
        ),
        (4, "persona", "set", 60, "a", r#"{"v":1,"content":"x"}"#),
        (4, "persona", "set", 61, "a", r#"{"v":1,"content":"y"}"#),
        (5, "original", "set", 70, "a", r#"{"v":1,"field":"note"}"#),
        (6, "conversation", "set", 80, "a", r#"{"v":1}"#),
        (7, "document", "create", 90, "z", r#"{"v":1}"#),
        (7, "document", "create", 85, "y", r#"{"v":1}"#),
        (8, "blob", "create", 95, "a", r#"{"v":1}"#),
        (9, "marker", "set", 99, "a", r#"{"v":1}"#),
    ];
    seed_v6(&path, &rows).await;
    let s = SqliteStorage::open(&path).await.unwrap();
    drop(s);
    let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    let got: Vec<(Uuid, String, String, String)> =
        sqlx::query_as("SELECT key, field, hlc, device_id FROM stamps ORDER BY key, field")
            .fetch_all(&pool)
            .await
            .unwrap();
    let want =
        |k: u128, f: &str, ms: u64, d: &str| (uid(k), f.to_owned(), hlc(ms).encode(), d.to_owned());
    assert_eq!(
        got,
        [
            want(1, "summary", 30, "b"),
            want(3, "create", 35, "b"),
            want(3, "note", 50, "a"),
            want(4, "content", 61, "a"),
            want(5, "original:note", 70, "a"),
            want(6, "row", 80, "a"),
            want(7, "create", 85, "y"),
            want(8, "create", 95, "a"),
        ]
    );
}

const L: &str = "aaaa000000000000";
const S: &str = "bbbb000000000000";

async fn merged_pair(f: &Fixture) -> Box<dyn WriteTx> {
    let mut tx = f.s.begin_write().await.unwrap();
    tx.insert_node(&node(2, S, "Ana", 100)).await.unwrap();
    tx.insert_node(&node(1, L, "Ana", 200)).await.unwrap();
    let key = NodeKey {
        node_type: NodeType::Person,
        norm: Some("ana".into()),
    };
    let members = tx.group_members(&key).await.unwrap();
    assert_eq!(members, [uid(2), uid(1)]);
    tx.set_survivor(members[0], &members, 300).await.unwrap();
    tx
}

#[tokio::test]
async fn nodes_by_prefix_follows_redirects_in_both_paths() {
    let f = open().await;
    let mut tx = merged_pair(&f).await;
    for prefix in ["aaaa", "bbbb", ""] {
        let got = tx.nodes_by_prefix(prefix).await.unwrap();
        assert_eq!(got.len(), 1, "{prefix:?}");
        assert_eq!(got[0].id, uid(2));
    }
    assert_eq!(tx.resolve_node(uid(1)).await.unwrap(), uid(2));
    assert_eq!(tx.resolve_node(uid(2)).await.unwrap(), uid(2));
    tx.commit().await.unwrap();
    let got = f.s.nodes_by_prefix("aaaa").await.unwrap();
    assert_eq!((got.len(), got[0].id), (1, uid(2)));
    assert_eq!(f.s.nodes_by_prefix("bbbb").await.unwrap().len(), 1);
}

#[tokio::test]
async fn self_nodes_group_by_type_alone() {
    let f = open().await;
    let mut tx = f.s.begin_write().await.unwrap();
    for (n, h, name) in [(1, L, "Me"), (2, S, "Myself")] {
        let mut me = node(n, h, name, n as i64);
        me.node_type = NodeType::Self_;
        tx.insert_node(&me).await.unwrap();
    }
    let key = tx.node_key(uid(1)).await.unwrap().unwrap();
    assert_eq!(
        key,
        NodeKey {
            node_type: NodeType::Self_,
            norm: None
        }
    );
    assert_eq!(tx.group_members(&key).await.unwrap(), [uid(1), uid(2)]);
    assert!(tx.node_exists(uid(1)).await.unwrap());
    assert!(!tx.node_exists(uid(9)).await.unwrap());
    assert!(tx.node_key(uid(9)).await.unwrap().is_none());
}

#[tokio::test]
async fn tombstones_are_idempotent() {
    let f = open().await;
    let mut tx = f.s.begin_write().await.unwrap();
    assert!(!tx.is_tombstoned(uid(5)).await.unwrap());
    tx.add_tombstone(uid(5)).await.unwrap();
    tx.add_tombstone(uid(5)).await.unwrap();
    assert!(tx.is_tombstoned(uid(5)).await.unwrap());
}

async fn fts_aliases(pool: &SqlitePool, id: u128) -> Option<String> {
    sqlx::query_scalar("SELECT aliases FROM node_fts WHERE node_id = ?1")
        .bind(uid(id))
        .fetch_optional(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn alias_update_and_delete_refresh_fts() {
    let f = open().await;
    let mut tx = f.s.begin_write().await.unwrap();
    tx.insert_node(&node(1, L, "Ana", 1)).await.unwrap();
    assert!(tx.insert_alias(uid(1), "zed", "zed", 1).await.unwrap());
    tx.upsert_alias(uid(1), "ZED", "zed", 2).await.unwrap();
    tx.upsert_alias(uid(1), "zed", "zed", 3).await.unwrap();
    tx.commit().await.unwrap();
    let pool = raw(&f).await;
    assert_eq!(fts_aliases(&pool, 1).await.as_deref(), Some("ZED"));
    let mut tx = f.s.begin_write().await.unwrap();
    tx.clear_group_state(&[uid(1)]).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(fts_aliases(&pool, 1).await.as_deref(), Some(""));
}

#[tokio::test]
async fn delete_node_of_a_survivor_with_redirects_succeeds() {
    let f = open().await;
    let mut tx = merged_pair(&f).await;
    tx.insert_alias(uid(2), "Anita", "anita", 1).await.unwrap();
    tx.delete_node(uid(2)).await.unwrap();
    tx.commit().await.unwrap();
    let pool = raw(&f).await;
    let redirects: i64 = sqlx::query_scalar("SELECT count(*) FROM node_redirects")
        .fetch_one(&pool)
        .await
        .unwrap();
    let nodes: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM nodes")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!((redirects, nodes), (0, vec![uid(1)]));
    let fts: i64 = sqlx::query_scalar("SELECT count(*) FROM node_fts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(fts, 0);
}

#[tokio::test]
async fn hard_delete_removes_fts_and_detaches_document() {
    use hippocampus::domain::{Author, DocKind, LangTag};
    use hippocampus::storage::{NewDocument, NewEdge};
    let f = open().await;
    let mut tx = f.s.begin_write().await.unwrap();
    tx.insert_node(&node(1, L, "Ana", 1)).await.unwrap();
    tx.insert_node(&node(2, S, "Ben", 2)).await.unwrap();
    tx.insert_document(&NewDocument {
        id: uid(7),
        handle_key: "dddd000000000000".into(),
        kind: DocKind::Reflection,
        author: Author::Agent,
        client: "test".into(),
        lang: LangTag::new("en").unwrap(),
        text: "invented walk text".into(),
        text_hash: "ab".repeat(32),
        occurred_at: None,
        at_ms: 3,
    })
    .await
    .unwrap();
    tx.link_node_document(uid(1), uid(7), 3).await.unwrap();
    tx.insert_edge(&NewEdge {
        id: uid(8),
        src: uid(1),
        dst: uid(2),
        edge_type: "friend_of".into(),
        note: None,
        source_doc_id: Some(uid(7)),
        at_ms: 4,
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let pool = raw(&f).await;
    let doc_fts = |pool: SqlitePool| async move {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM doc_fts")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    assert_eq!(doc_fts(pool.clone()).await, 1);
    let mut tx = f.s.begin_write().await.unwrap();
    tx.delete_document(uid(7)).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(doc_fts(pool.clone()).await, 0);
    let source: Option<Uuid> = sqlx::query_scalar("SELECT source_doc_id FROM edges")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(source, None);
    let mut tx = f.s.begin_write().await.unwrap();
    tx.delete_node(uid(1)).await.unwrap();
    tx.commit().await.unwrap();
    let ids: Vec<Option<Uuid>> = sqlx::query_scalar("SELECT source_doc_id FROM edges")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(ids.is_empty(), "incident edge removed with the node");
    let links: i64 = sqlx::query_scalar("SELECT count(*) FROM node_documents")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(links, 0);
}

#[tokio::test]
async fn group_changes_returns_node_and_incident_edge_changes_in_seq_order() {
    let f = open().await;
    let e = hippocampus::domain::edge_id(&uid(1), &uid(2), &EdgeType::new("friend_of").unwrap());
    let edge = Change::EdgeCreate(
        e,
        EdgeCreate {
            v: PAYLOAD_V,
            src_id: uid(1),
            dst_id: uid(2),
            edge_type: EdgeType::new("friend_of").unwrap(),
            note: None,
            source_doc_id: None,
            created_at: 1,
        },
    );
    let note = Change::EdgeUpdate(
        e,
        EdgeSet {
            v: PAYLOAD_V,
            set: EdgeFields {
                note: Some("n".into()),
            },
        },
    );
    let summary = Change::NodeUpdate(
        uid(1),
        NodeSet {
            v: PAYLOAD_V,
            set: NodeFields {
                name: None,
                summary: Some("s".into()),
                status: None,
            },
        },
    );
    let alias = |n: u128, a: &str| {
        Change::NodeAddAlias(
            uid(n),
            NodeAddAlias {
                v: PAYLOAD_V,
                alias: a.into(),
            },
        )
    };
    let steps = [
        (create(1, "Ana"), false, true),
        (create(3, "Cid"), false, false),
        (edge, false, true),
        (alias(1, "gone"), true, false),
        (note, false, true),
        (summary, false, true),
        (alias(3, "other"), false, false),
    ];
    let mut tx = f.s.begin_write().await.unwrap();
    let mut expected = Vec::new();
    for (i, (change, scrub, wanted)) in steps.into_iter().enumerate() {
        let rec = record("d", i as u64 + 1, change);
        tx.append_applied(&rec, scrub).await.unwrap();
        if wanted {
            expected.push(rec.change_id);
        }
    }
    let got = tx.group_changes(&[uid(1)]).await.unwrap();
    assert_eq!(
        got.iter().map(|r| r.change_id).collect::<Vec<_>>(),
        expected
    );
    let both = tx.group_changes(&[uid(1), uid(2)]).await.unwrap();
    assert_eq!(both.len(), expected.len());
    let origin = tx.edge_origin(e).await.unwrap().unwrap();
    assert_eq!((origin.src, origin.dst), (uid(1), uid(2)));
    assert!(tx.edge_origin(uid(99)).await.unwrap().is_none());
}

#[tokio::test]
async fn changes_after_pages_and_persona_versions_list_newest_first() {
    use hippocampus::domain::PersonaSection;
    use hippocampus::domain::change::PersonaSet;
    let f = open().await;
    let set = |content: &str, base: Hlc| {
        Change::PersonaSet(
            hippocampus::domain::persona_id(PersonaSection::Identity),
            PersonaSet {
                v: PAYLOAD_V,
                section: PersonaSection::Identity,
                content: content.into(),
                client: "test".into(),
                base_rev: base.encode(),
            },
        )
    };
    let mut tx = f.s.begin_write().await.unwrap();
    tx.append_applied(&record("a", 10, set("one", Hlc::ZERO)), false)
        .await
        .unwrap();
    tx.append_applied(&record("b", 20, set("two", hlc(10))), false)
        .await
        .unwrap();
    tx.append_applied(&record("c", 30, set("three", hlc(10))), true)
        .await
        .unwrap();
    tx.append_applied(&record("a", 40, create(1, "Ana")), false)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let first = f.s.changes_after(0, 2).await.unwrap();
    assert_eq!(first.len(), 2);
    let rest = f.s.changes_after(first[1].seq, 10).await.unwrap();
    assert_eq!(rest.len(), 2);
    assert!(matches!(rest[0].record.change, Change::Scrubbed(..)));
    let versions =
        f.s.persona_versions(PersonaSection::Identity)
            .await
            .unwrap();
    let got: Vec<_> = versions
        .iter()
        .map(|v| (v.content.as_str(), v.device_id.as_str(), v.base_rev))
        .collect();
    assert_eq!(got, [("two", "b", hlc(10)), ("one", "a", Hlc::ZERO)]);
    assert_eq!(versions[0].rev, hlc(20));
}

#[tokio::test]
async fn applied_upserts_merge_by_rule() {
    use hippocampus::domain::AttachmentOwner;
    use hippocampus::storage::{NewAttachment, NewBlob, NewEdge};
    let f = open().await;
    let sha = "ab".repeat(32);
    let attach = |caption: Option<&str>, at_ms| NewAttachment {
        owner_id: uid(1),
        owner: AttachmentOwner::Node,
        blob_sha256: sha.clone(),
        caption: caption.map(str::to_owned),
        at_ms,
    };
    let edge = |doc: Option<u128>, at_ms| NewEdge {
        id: uid(8),
        src: uid(1),
        dst: uid(2),
        edge_type: "friend_of".into(),
        note: None,
        source_doc_id: doc.map(uid),
        at_ms,
    };
    let mut tx = f.s.begin_write().await.unwrap();
    tx.insert_node(&node(1, L, "Ana", 1)).await.unwrap();
    tx.insert_node(&node(2, S, "Ben", 2)).await.unwrap();
    let blob = NewBlob {
        sha256: sha.clone(),
        mime: "image/png".into(),
        size: 1,
        at_ms: 5,
    };
    tx.put_blob(&blob).await.unwrap();
    tx.put_blob(&NewBlob { size: 2, ..blob }).await.unwrap();
    tx.upsert_attachment(&attach(None, 20)).await.unwrap();
    tx.upsert_attachment(&attach(Some("zeta"), 10))
        .await
        .unwrap();
    tx.upsert_attachment(&attach(Some("alpha"), 30))
        .await
        .unwrap();
    tx.upsert_attachment(&attach(None, 40)).await.unwrap();
    tx.put_edge(&edge(None, 50), false).await.unwrap();
    tx.put_edge(&edge(None, 60), false).await.unwrap();
    tx.commit().await.unwrap();
    let pool = raw(&f).await;
    let a: (Option<String>, i64) = sqlx::query_as("SELECT caption, created_at FROM attachments")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(a, (Some("alpha".to_owned()), 10));
    let size: i64 = sqlx::query_scalar("SELECT size FROM blobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(size, 2);
    let created: i64 = sqlx::query_scalar("SELECT created_at FROM edges")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(created, 50);
    let mut tx = f.s.begin_write().await.unwrap();
    tx.put_edge(&edge(None, 45), true).await.unwrap();
    tx.commit().await.unwrap();
    let created: i64 = sqlx::query_scalar("SELECT created_at FROM edges")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(created, 45);
}
