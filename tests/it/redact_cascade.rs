use crate::replica;

use std::sync::Arc;

use hippocampus::domain::change::{
    AttachmentAdd, BlobCreate, ConversationSet, DocumentCreate, EdgeCreate, EdgeFields, EdgeSet,
    NodeCreate, NodeFields, NodeSet, OriginalSet, PAYLOAD_V, REDACT_V, Redact,
};
use hippocampus::domain::{
    AttachmentOwner, Author, Change, ChangeRecord, DocKind, EdgeType, LangTag, NodeType,
    OriginalEntity, OriginalField, RedactTarget, blob_id, conversation_id, document_id, edge_id,
    normalize_text, text_hash,
};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::{Purge, Storage};
use replica::{Replica, interleavings, rec};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const CANARY: &str = "zqxkanarywombat";
const CHANGES_CANARY: &str = "SELECT count(*) FROM changes WHERE payload LIKE ?1";

fn uid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn sha_of(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn node(c: u128, id: u128, ms: u64, name: &str) -> ChangeRecord {
    let p = NodeCreate {
        v: PAYLOAD_V,
        node_type: NodeType::Person,
        name: name.into(),
        summary: (id == 100).then(|| format!("{CANARY} summary")),
        created_at: ms as i64,
    };
    rec(c, "a", ms, 0, Change::NodeCreate(uid(id), p))
}

fn edge(c: u128, dev: &str, ms: u64, s: u128, d: u128) -> (Uuid, ChangeRecord) {
    let ty = EdgeType::new("friend_of").unwrap();
    let id = edge_id(&uid(s), &uid(d), &ty);
    let p = EdgeCreate {
        v: PAYLOAD_V,
        src_id: uid(s),
        dst_id: uid(d),
        edge_type: ty,
        note: Some(format!("{CANARY} note {c}")),
        source_doc_id: None,
        created_at: ms as i64,
    };
    (id, rec(c, dev, ms, 0, Change::EdgeCreate(id, p)))
}

fn blob(c: u128, ms: u64, sha: &str) -> ChangeRecord {
    let p = BlobCreate {
        v: PAYLOAD_V,
        sha256: sha.into(),
        mime: "image/png".into(),
        size: 4,
        created_at: ms as i64,
    };
    rec(c, "a", ms, 0, Change::BlobCreate(blob_id(sha), p))
}

fn attach(
    c: u128,
    dev: &str,
    ms: u64,
    owner: (Uuid, AttachmentOwner),
    sha: &str,
    caption: &str,
) -> ChangeRecord {
    let p = AttachmentAdd {
        v: PAYLOAD_V,
        owner: owner.1,
        blob_sha256: sha.into(),
        caption: Some(caption.into()),
        created_at: ms as i64,
    };
    rec(c, dev, ms, 0, Change::AttachmentAdd(owner.0, p))
}

fn node_owner(n: u128) -> (Uuid, AttachmentOwner) {
    (uid(n), AttachmentOwner::Node)
}

fn redact(c: u128, ms: u64, id: Uuid, target: RedactTarget) -> ChangeRecord {
    let p = Redact {
        v: REDACT_V,
        target,
    };
    rec(c, "a", ms, 0, Change::Redact(id, p))
}

async fn count(r: &Replica, sql: &'static str) -> i64 {
    let pool = r.pool().await;
    let n: i64 = sqlx::query_scalar(sql).fetch_one(&pool).await.unwrap();
    pool.close().await;
    n
}

async fn canary_rows(r: &Replica, sql: &'static str) -> i64 {
    let pool = r.pool().await;
    let n: i64 = sqlx::query_scalar(sql)
        .bind(format!("%{CANARY}%"))
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    n
}

async fn with_blobs(r: &Replica, store: &BlobStore) -> MemoryService {
    let storage: Arc<dyn Storage> = r.storage.clone();
    MemoryService::open(storage, Arc::new(SemanticService::off()))
        .await
        .unwrap()
        .with_blobs(store.clone())
}

#[tokio::test]
async fn cascade_converges_in_every_interleaving() {
    let sha = "b".repeat(64);
    let (e1, e1_create) = edge(5, "a", 1_500, 100, 101);
    let base = vec![
        node(1, 100, 1_000, "Teo Brandt"),
        node(2, 101, 1_100, "Pia Lund"),
        node(3, 102, 1_200, "Ona Reed"),
        e1_create,
        blob(6, 1_600, &sha),
        attach(
            7,
            "a",
            1_700,
            node_owner(100),
            &sha,
            &format!("{CANARY} caption"),
        ),
    ];
    let a_tail = [redact(10, 5_000, uid(100), RedactTarget::Node)];
    let note = EdgeSet {
        v: PAYLOAD_V,
        set: EdgeFields {
            note: Some(format!("{CANARY} late note")),
        },
    };
    let original = OriginalSet {
        v: PAYLOAD_V,
        entity: OriginalEntity::Edge,
        field: OriginalField::Note,
        lang: LangTag::new("de").unwrap(),
        text: format!("{CANARY} original"),
        created_at: 6_200,
    };
    let summary = NodeSet {
        v: PAYLOAD_V,
        set: NodeFields {
            name: None,
            summary: Some(format!("{CANARY} late summary")),
            status: None,
        },
    };
    let b_tail = [
        rec(20, "b", 6_000, 0, Change::EdgeUpdate(e1, note)),
        edge(21, "b", 6_100, 102, 100).1,
        rec(22, "b", 6_200, 0, Change::OriginalSet(e1, original)),
        attach(23, "b", 6_300, node_owner(101), &sha, "shared bytes"),
        rec(24, "b", 6_400, 0, Change::NodeUpdate(uid(100), summary)),
    ];
    let orders = interleavings(a_tail.len(), b_tail.len(), 10, 0x9E37_79B9_7F4A_7C15);
    assert_eq!(orders.len(), 6);
    let mut dumps = Vec::new();
    for order in &orders {
        let r = Replica::open().await;
        r.apply(&base).await.unwrap();
        let (mut ai, mut bi) = (0, 0);
        for take_a in order {
            let next = if *take_a {
                ai += 1;
                &a_tail[ai - 1]
            } else {
                bi += 1;
                &b_tail[bi - 1]
            };
            r.apply(std::slice::from_ref(next)).await.unwrap();
        }
        assert_eq!(canary_rows(&r, CHANGES_CANARY).await, 0);
        assert_eq!(count(&r, "SELECT count(*) FROM edges").await, 0);
        assert_eq!(count(&r, "SELECT count(*) FROM attachments").await, 0);
        assert_eq!(count(&r, "SELECT count(*) FROM blobs").await, 0);
        assert_eq!(count(&r, "SELECT count(*) FROM originals").await, 0);
        assert_eq!(count(&r, "SELECT count(*) FROM nodes").await, 2);
        dumps.push(r.dump().await);
    }
    assert!(dumps.windows(2).all(|w| w[0] == w[1]), "dumps differ");
}

fn conversation(c: u128, ms: u64, ext: &str, sha: &str) -> ChangeRecord {
    let p = ConversationSet {
        v: PAYLOAD_V,
        client: "claude".into(),
        external_id: ext.into(),
        title: "Chat".into(),
        text: "hello".into(),
        project: None,
        started_at: None,
        ended_at: None,
        msg_count: None,
        raw_sha256: Some(sha.into()),
        created_at: ms as i64,
    };
    rec(
        c,
        "a",
        ms,
        0,
        Change::ConversationSet(conversation_id("claude", ext), p),
    )
}

fn document(c: u128, ms: u64, text: &str) -> (Uuid, ChangeRecord) {
    let text = normalize_text(text);
    let hash = text_hash(&text);
    let id = document_id(&hash);
    let p = DocumentCreate {
        v: PAYLOAD_V,
        kind: DocKind::Journal,
        author: Author::User,
        client: "claude".into(),
        lang: LangTag::new("en").unwrap(),
        text,
        text_hash: hash,
        occurred_at: None,
        created_at: ms as i64,
    };
    (id, rec(c, "a", ms, 0, Change::DocumentCreate(id, p)))
}

async fn tombstoned(r: &Replica, id: Uuid) -> bool {
    !r.storage.tombstoned(&[id]).await.unwrap().is_empty()
}

fn base_graph(sha: &str) -> Vec<ChangeRecord> {
    vec![
        node(1, 100, 1_000, "Teo Brandt"),
        node(2, 101, 1_100, "Pia Lund"),
        node(3, 102, 1_200, "Ona Reed"),
        edge(5, "a", 1_500, 100, 101).1,
        edge(6, "a", 1_550, 102, 100).1,
        blob(7, 1_600, sha),
        attach(8, "a", 1_700, node_owner(100), sha, "caption"),
        conversation(9, 1_800, "conv-1", sha),
    ]
}

#[tokio::test]
async fn invariants_hold() {
    let sha = "c".repeat(64);
    let r = Replica::open().await;
    r.apply(&base_graph(&sha)).await.unwrap();
    r.apply(&[redact(20, 5_000, uid(100), RedactTarget::Node)])
        .await
        .unwrap();
    r.apply(&[edge(21, "b", 6_000, 101, 100).1]).await.unwrap();
    let i1 = "SELECT count(*) FROM changes WHERE payload = 'null' \
              AND entity_id NOT IN (SELECT entity_id FROM tombstones)";
    assert_eq!(count(&r, i1).await, 0);
    let i2 = "SELECT count(*) FROM changes c WHERE entity = 'edge' AND op = 'create' \
              AND payload <> 'null' AND EXISTS (SELECT 1 FROM tombstones t WHERE \
              lower(hex(t.entity_id)) IN (replace(json_extract(c.payload, '$.src_id'), '-', ''), \
              replace(json_extract(c.payload, '$.dst_id'), '-', '')))";
    assert_eq!(count(&r, i2).await, 0);
    assert!(tombstoned(&r, blob_id(&sha)).await);
    assert_eq!(count(&r, "SELECT count(*) FROM blobs").await, 0);
    assert_eq!(count(&r, "SELECT count(*) FROM attachments").await, 0);
    let refs = "SELECT count(*) FROM conversations WHERE raw_sha256 IS NOT NULL";
    assert_eq!(count(&r, refs).await, 0);
    assert_eq!(count(&r, "SELECT count(*) FROM conversations").await, 1);
}

#[tokio::test]
async fn late_edge_to_dead_node_is_scrubbed_and_tombstoned() {
    let sha = "d".repeat(64);
    let r = Replica::open().await;
    r.apply(&base_graph(&sha)).await.unwrap();
    r.apply(&[redact(20, 5_000, uid(100), RedactTarget::Node)])
        .await
        .unwrap();
    let late_edge = edge(21, "b", 6_000, 101, 100);
    r.apply(&[late_edge.1]).await.unwrap();
    assert!(tombstoned(&r, late_edge.0).await);
    assert_eq!(canary_rows(&r, CHANGES_CANARY).await, 0);
    assert_eq!(count(&r, "SELECT count(*) FROM edges").await, 0);
}

#[tokio::test]
async fn late_edge_update_after_scrub_is_not_missing_dependency() {
    let sha = "e".repeat(64);
    let r = Replica::open().await;
    r.apply(&base_graph(&sha)).await.unwrap();
    r.apply(&[redact(20, 5_000, uid(100), RedactTarget::Node)])
        .await
        .unwrap();
    let e1 = edge(5, "a", 1_500, 100, 101).0;
    let note = EdgeSet {
        v: PAYLOAD_V,
        set: EdgeFields {
            note: Some(format!("{CANARY} late note")),
        },
    };
    let update = rec(22, "b", 6_000, 0, Change::EdgeUpdate(e1, note));
    r.apply(&[update]).await.unwrap();
    assert_eq!(canary_rows(&r, CHANGES_CANARY).await, 0);
}

#[tokio::test]
async fn document_owner_kills_blob() {
    let sha = "f".repeat(64);
    let (d, d_create) = document(1, 1_000, &format!("{CANARY} afternoon with Pia."));
    let r = Replica::open().await;
    r.apply(&[
        d_create,
        blob(2, 1_100, &sha),
        attach(3, "a", 1_200, (d, AttachmentOwner::Document), &sha, "scan"),
    ])
    .await
    .unwrap();
    assert_eq!(count(&r, "SELECT count(*) FROM blobs").await, 1);
    r.apply(&[redact(4, 2_000, d, RedactTarget::Document)])
        .await
        .unwrap();
    assert!(tombstoned(&r, blob_id(&sha)).await);
    assert_eq!(count(&r, "SELECT count(*) FROM blobs").await, 0);
    assert_eq!(count(&r, "SELECT count(*) FROM attachments").await, 0);
    assert_eq!(count(&r, "SELECT count(*) FROM documents").await, 0);
}

#[tokio::test]
async fn conversation_raw_blob_nulled() {
    let sha = "9".repeat(64);
    let r = Replica::open().await;
    r.apply(&base_graph(&sha)).await.unwrap();
    let refs = "SELECT count(*) FROM conversations WHERE raw_sha256 IS NOT NULL";
    assert_eq!(count(&r, refs).await, 1);
    r.apply(&[redact(20, 5_000, uid(100), RedactTarget::Node)])
        .await
        .unwrap();
    assert_eq!(count(&r, refs).await, 0);
    r.apply(&[conversation(21, 6_000, "conv-2", &sha)])
        .await
        .unwrap();
    assert_eq!(count(&r, refs).await, 0);
    assert_eq!(count(&r, "SELECT count(*) FROM conversations").await, 2);
}

async fn blob_fixture(
    bytes: &[u8],
) -> (Replica, tempfile::TempDir, BlobStore, MemoryService, String) {
    let r = Replica::open().await;
    let dir = tempfile::TempDir::new().unwrap();
    let store = BlobStore::new(dir.path().join("blobs"));
    let sha = sha_of(bytes);
    store.put(&sha, bytes).unwrap();
    let memory = with_blobs(&r, &store).await;
    (r, dir, store, memory, sha)
}

#[tokio::test]
async fn purge_removes_blob_files() {
    let (r, _dir, store, memory, sha) = blob_fixture(b"png-bytes-a").await;
    memory.apply(&base_graph(&sha)).await.unwrap();
    assert!(store.has(&sha).unwrap());
    memory
        .apply(&[redact(20, 5_000, uid(100), RedactTarget::Node)])
        .await
        .unwrap();
    assert!(!store.has(&sha).unwrap());
    assert!(!r.storage.purge_pending().await.unwrap());
}

#[tokio::test]
async fn apply_without_redact_never_purges() {
    let (r, _dir, store, memory, sha) = blob_fixture(b"png-bytes-b").await;
    memory.apply(&base_graph(&sha)).await.unwrap();
    assert!(!r.storage.purge_pending().await.unwrap());
    assert_eq!(memory.purge_if_pending().await, Purge::Clean);
    assert!(store.has(&sha).unwrap());
}

#[tokio::test]
async fn sweep_runs_without_flag() {
    let bytes = b"png-bytes-c";
    let (r, _dir, store, memory, sha) = blob_fixture(bytes).await;
    memory.apply(&base_graph(&sha)).await.unwrap();
    memory
        .apply(&[redact(20, 5_000, uid(100), RedactTarget::Node)])
        .await
        .unwrap();
    assert!(!r.storage.purge_pending().await.unwrap());
    store.put(&sha, bytes).unwrap();
    assert_eq!(memory.purge_if_pending().await, Purge::Clean);
    assert!(!store.has(&sha).unwrap());
}

#[tokio::test]
async fn redact_keeps_purge_flag_until_done() {
    let r = Replica::open().await;
    r.apply(&[node(1, 100, 1_000, "Teo Brandt")]).await.unwrap();
    let reader = r.pool().await;
    let mut conn = reader.acquire().await.unwrap();
    sqlx::query("BEGIN").execute(&mut *conn).await.unwrap();
    let _: i64 = sqlx::query_scalar("SELECT count(*) FROM nodes")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    r.apply(&[redact(20, 5_000, uid(100), RedactTarget::Node)])
        .await
        .unwrap();
    assert!(r.storage.purge_pending().await.unwrap());
    sqlx::query("COMMIT").execute(&mut *conn).await.unwrap();
    drop(conn);
    assert_eq!(r.memory.purge_if_pending().await, Purge::Done);
    assert!(!r.storage.purge_pending().await.unwrap());
}
