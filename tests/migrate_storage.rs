use std::path::Path;

use hippocampus::domain::change::{MarkerSet, NodeCreate, OriginalSet, PAYLOAD_V};
use hippocampus::domain::{
    AGENT_K_MARKER, AttachmentOwner, Author, Change, ChangeRecord, DocKind, Hlc, LangTag, NodeType,
    OriginalEntity, OriginalField, PersonaSection, marker_id,
};
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{
    NewAttachment, NewBlob, NewConversation, NewDocument, NewEdge, NewNode, NewOriginal,
    PersonaRow, Storage, StorageError, TableCounts,
};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use uuid::Uuid;

const AT: i64 = 1_765_000_000_000;

async fn open() -> (TempDir, SqliteStorage) {
    let dir = TempDir::new().unwrap();
    let s = SqliteStorage::open(&dir.path().join("h.db")).await.unwrap();
    (dir, s)
}

async fn raw(path: &Path) -> SqlitePool {
    SqlitePool::connect_with(SqliteConnectOptions::new().filename(path))
        .await
        .unwrap()
}

async fn table_rows(pool: &SqlitePool, table: &'static str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn originals_rows(pool: &SqlitePool) -> i64 {
    table_rows(pool, "originals").await
}

fn node(key: &str, name: &str) -> NewNode {
    NewNode {
        id: Uuid::now_v7(),
        handle_key: key.to_owned(),
        node_type: NodeType::Person,
        name: name.to_owned(),
        name_norm: name.to_lowercase(),
        summary: None,
        at_ms: AT,
    }
}

fn document(key: &str) -> NewDocument {
    NewDocument {
        id: Uuid::now_v7(),
        handle_key: key.to_owned(),
        kind: DocKind::Reflection,
        author: Author::Agent,
        client: "test".to_owned(),
        lang: LangTag::new("en").unwrap(),
        text: "Went for a walk".to_owned(),
        text_hash: "ab".repeat(32),
        occurred_at: None,
        at_ms: AT,
    }
}

fn original(owner: Uuid, field: OriginalField) -> NewOriginal {
    NewOriginal {
        entity_id: owner,
        entity: OriginalEntity::Node,
        field,
        lang: LangTag::new("es").unwrap(),
        text: "Nombre".to_owned(),
        at_ms: AT,
    }
}

fn sha(c: char) -> String {
    c.to_string().repeat(64)
}

fn blob(sha256: String) -> NewBlob {
    NewBlob {
        sha256,
        mime: "image/png".to_owned(),
        size: 12,
        at_ms: AT,
    }
}

fn attachment(owner_id: Uuid, blob_sha256: String) -> NewAttachment {
    NewAttachment {
        owner_id,
        owner: AttachmentOwner::Node,
        blob_sha256,
        caption: Some("On the hook".to_owned()),
        at_ms: AT,
    }
}

fn conversation(id: Uuid, raw_sha256: Option<String>) -> NewConversation {
    NewConversation {
        id,
        client: "claude-code".to_owned(),
        external_id: "s-1".to_owned(),
        title: "Glaze notes".to_owned(),
        text: "# Glaze notes\r\n".to_owned(),
        project: None,
        started_at: Some(AT),
        ended_at: None,
        msg_count: Some(2),
        raw_sha256,
        at_ms: AT,
    }
}

fn record(change: Change, ms: u64) -> ChangeRecord {
    ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: "dev".to_owned(),
        hlc: Hlc { ms, counter: 0 },
        change,
    }
}

fn node_change(id: Uuid) -> Change {
    Change::NodeCreate(
        id,
        NodeCreate {
            v: PAYLOAD_V,
            node_type: NodeType::Person,
            name: "Ana".to_owned(),
            summary: None,
            created_at: AT,
        },
    )
}

#[tokio::test]
async fn counts_see_uncommitted_rows_and_roll_back() {
    let (dir, s) = open().await;
    let pool = raw(&dir.path().join("h.db")).await;
    let (a, b) = (
        node("aaaa000000000000", "Ana"),
        node("bbbb000000000000", "Bo"),
    );
    let doc = document("dddd000000000000");
    let edge_id = Uuid::now_v7();
    let marker = marker_id(AGENT_K_MARKER);

    let mut tx = s.begin_write().await.unwrap();
    assert_eq!(tx.table_counts().await.unwrap(), TableCounts::default());
    tx.insert_node(&a).await.unwrap();
    tx.insert_node(&b).await.unwrap();
    assert!(tx.insert_alias(a.id, "Anita", "anita", AT).await.unwrap());
    tx.insert_document(&doc).await.unwrap();
    assert!(tx.link_node_document(a.id, doc.id, AT).await.unwrap());
    tx.insert_edge(&NewEdge {
        id: edge_id,
        src: a.id,
        dst: b.id,
        edge_type: "knows".to_owned(),
        note: None,
        source_doc_id: Some(doc.id),
        at_ms: AT,
    })
    .await
    .unwrap();
    tx.insert_original(&original(a.id, OriginalField::Name))
        .await
        .unwrap();
    tx.put_persona(&PersonaRow {
        section: PersonaSection::Identity,
        content: "Calm.".to_owned(),
        updated_by: "agent-k".to_owned(),
        rev: Hlc {
            ms: AT as u64,
            counter: 0,
        },
    })
    .await
    .unwrap();
    tx.insert_blob(&blob(sha('a'))).await.unwrap();
    tx.insert_attachment(&attachment(a.id, sha('a')))
        .await
        .unwrap();
    tx.insert_conversation(&conversation(Uuid::now_v7(), Some(sha('a'))))
        .await
        .unwrap();
    tx.append_change(&record(node_change(a.id), 1))
        .await
        .unwrap();
    tx.append_change(&record(
        Change::MarkerSet(
            marker,
            MarkerSet {
                v: PAYLOAD_V,
                name: AGENT_K_MARKER.to_owned(),
                source_sha256: "cd".repeat(32),
            },
        ),
        2,
    ))
    .await
    .unwrap();

    assert_eq!(
        tx.table_counts().await.unwrap(),
        TableCounts {
            nodes: 2,
            node_aliases: 1,
            edges: 1,
            documents: 1,
            node_documents: 1,
            originals: 1,
            persona: 1,
            conversations: 1,
            blobs: 1,
            attachments: 1,
            changes: 2,
        }
    );
    assert!(tx.change_exists(a.id).await.unwrap());
    assert!(tx.change_exists(marker).await.unwrap());
    assert!(!tx.change_exists(b.id).await.unwrap());
    assert_eq!(originals_rows(&pool).await, 0);
    assert_eq!(table_rows(&pool, "blobs").await, 0);
    assert_eq!(table_rows(&pool, "attachments").await, 0);
    assert_eq!(table_rows(&pool, "conversations").await, 0);

    drop(tx);
    assert_eq!(originals_rows(&pool).await, 0);
    let mut tx = s.begin_write().await.unwrap();
    assert_eq!(tx.table_counts().await.unwrap(), TableCounts::default());
    assert!(!tx.change_exists(a.id).await.unwrap());
}

#[tokio::test]
async fn committed_original_is_visible() {
    let (dir, s) = open().await;
    let pool = raw(&dir.path().join("h.db")).await;
    let n = node("aaaa000000000000", "Ana");
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_node(&n).await.unwrap();
    tx.insert_original(&original(n.id, OriginalField::Name))
        .await
        .unwrap();
    tx.append_change(&record(
        Change::OriginalSet(
            n.id,
            OriginalSet {
                v: PAYLOAD_V,
                entity: OriginalEntity::Node,
                field: OriginalField::Name,
                lang: LangTag::new("es").unwrap(),
                text: "Nombre".to_owned(),
                created_at: AT,
            },
        ),
        1,
    ))
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let (entity, field, lang, text): (String, String, String, String) =
        sqlx::query_as("SELECT entity, field, lang, text FROM originals")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((entity.as_str(), field.as_str()), ("node", "name"));
    assert_eq!((lang.as_str(), text.as_str()), ("es", "Nombre"));
    let (entity, op): (String, String) =
        sqlx::query_as("SELECT entity, op FROM changes WHERE entity_id = ?1")
            .bind(n.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!((entity.as_str(), op.as_str()), ("original", "set"));
}

#[tokio::test]
async fn duplicate_owner_and_field_violates_primary_key() {
    let (_dir, s) = open().await;
    let owner = Uuid::now_v7();
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_original(&original(owner, OriginalField::Name))
        .await
        .unwrap();
    tx.insert_original(&original(owner, OriginalField::Summary))
        .await
        .unwrap();
    let err = tx
        .insert_original(&original(owner, OriginalField::Name))
        .await
        .unwrap_err();
    assert!(matches!(err, StorageError::Sqlx(_)));
}

#[tokio::test]
async fn originals_checks_reject_bad_rows() {
    let (dir, s) = open().await;
    drop(s);
    let pool = raw(&dir.path().join("h.db")).await;
    let insert = |id: Vec<u8>, field: &'static str, entity: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO originals (entity_id, field, entity, lang, text, created_at) \
                 VALUES (?1, ?2, ?3, 'en', 'x', 1)",
            )
            .bind(id)
            .bind(field)
            .bind(entity)
            .execute(&pool)
            .await
        }
    };
    let ok = Uuid::now_v7().as_bytes().to_vec();
    assert!(insert(ok.clone(), "title", "node").await.is_err());
    assert!(insert(ok.clone(), "name", "persona").await.is_err());
    assert!(insert(vec![0; 15], "name", "node").await.is_err());
    assert!(insert(ok, "name", "node").await.is_ok());
}

#[tokio::test]
async fn archive_primary_keys_and_foreign_keys_hold() {
    let (_dir, s) = open().await;
    let owner = Uuid::now_v7();
    let mut tx = s.begin_write().await.unwrap();
    tx.insert_blob(&blob(sha('a'))).await.unwrap();
    assert!(tx.insert_blob(&blob(sha('a'))).await.is_err());
    tx.insert_attachment(&attachment(owner, sha('a')))
        .await
        .unwrap();
    assert!(
        tx.insert_attachment(&attachment(owner, sha('a')))
            .await
            .is_err()
    );
    assert!(
        tx.insert_attachment(&attachment(Uuid::now_v7(), sha('b')))
            .await
            .is_err()
    );
    assert!(
        tx.insert_conversation(&conversation(Uuid::now_v7(), Some(sha('b'))))
            .await
            .is_err()
    );
    tx.insert_conversation(&conversation(Uuid::now_v7(), None))
        .await
        .unwrap();
}

#[tokio::test]
async fn archive_checks_reject_bad_rows() {
    let (dir, s) = open().await;
    drop(s);
    let pool = raw(&dir.path().join("h.db")).await;
    let blob_row = |sha: String| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO blobs (sha256, mime, size, created_at) VALUES (?1, 'x/y', 1, 1)",
            )
            .bind(sha)
            .execute(&pool)
            .await
        }
    };
    assert!(blob_row("a".repeat(63)).await.is_err());
    assert!(blob_row("A".repeat(64)).await.is_err());
    assert!(blob_row(sha('a')).await.is_ok());

    let attach_row = |owner_id: Vec<u8>, owner: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO attachments (owner_id, blob_sha256, owner, created_at) \
                 VALUES (?1, ?2, ?3, 1)",
            )
            .bind(owner_id)
            .bind("a".repeat(64))
            .bind(owner)
            .execute(&pool)
            .await
        }
    };
    let id = Uuid::now_v7().as_bytes().to_vec();
    assert!(attach_row(id.clone(), "edge").await.is_err());
    assert!(attach_row(vec![0; 15], "node").await.is_err());
    assert!(attach_row(id, "node").await.is_ok());

    let conv_row = |id: Vec<u8>, msg_count: i64| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO conversations (id, client, external_id, title, text, msg_count, created_at) \
                 VALUES (?1, 'c', 'e', 't', 'x', ?2, 1)",
            )
            .bind(id)
            .bind(msg_count)
            .execute(&pool)
            .await
        }
    };
    let id = Uuid::now_v7().as_bytes().to_vec();
    assert!(conv_row(vec![0; 15], 1).await.is_err());
    assert!(conv_row(id.clone(), -1).await.is_err());
    assert!(conv_row(id, 0).await.is_ok());
}
