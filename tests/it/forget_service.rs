use crate::replica;

use std::sync::Arc;

use hippocampus::domain::change::{AttachmentAdd, BlobCreate, NodeCreate, NodeMerge, PAYLOAD_V};
use hippocampus::domain::{AttachmentOwner, Change, ErrorCode, NodeType, RedactTarget, blob_id};
use hippocampus::schemas::{
    ForgetPreview, ForgetRequest, ForgetResponse, PurgeName, ReadInput, RecallInput,
};
use hippocampus::services::{MemoryService, RecallService, SemanticService, ServiceError};
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use replica::{Replica, rec};
use serde_json::json;
use sha2::{Digest, Sha256};
use uuid::Uuid;

const LOSER: u128 = 900;
const TEXT: &str = "Met Zorvak Telemar by the pier today. Pia Lund joined us later.";

struct Fx {
    r: Replica,
    svc: MemoryService,
    blobs: BlobStore,
    node: String,
    doc: String,
}

fn sha_of(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn service(r: &Replica, blobs: &BlobStore) -> MemoryService {
    let storage: Arc<dyn Storage> = r.storage.clone();
    MemoryService::open(storage, Arc::new(SemanticService::off()))
        .await
        .unwrap()
        .with_blobs(blobs.clone())
}

fn req(handle: &str, with_documents: bool, confirm: Option<Uuid>) -> ForgetRequest {
    serde_json::from_value(json!({
        "v": 1, "handle": handle, "with_documents": with_documents, "confirm": confirm,
    }))
    .unwrap()
}

fn code_of(e: ServiceError) -> ErrorCode {
    match e {
        ServiceError::Invalid(issues) => issues[0].code,
        ServiceError::Storage(e) => panic!("storage error {e}"),
    }
}

fn preview(r: ForgetResponse) -> ForgetPreview {
    match r {
        ForgetResponse::Preview(p) => p,
        ForgetResponse::Done(_) => panic!("expected preview"),
    }
}

async fn fx() -> Fx {
    let r = Replica::open().await;
    let blobs = BlobStore::beside(&r.path);
    let out = r
        .remember(json!({
            "text": TEXT,
            "entities": [
                {"type": "Person", "name": "Zorvak Telemar", "aliases": ["Zor"], "summary": "A fisher."},
                {"type": "Person", "name": "Pia Lund"}
            ],
            "links": [{"from": "Zorvak Telemar", "type": "friend_of", "to": "Pia Lund", "note": "met at the pier"}]
        }))
        .await;
    let create = NodeCreate {
        v: PAYLOAD_V,
        node_type: NodeType::Person,
        name: "Zorvak Telemar".into(),
        summary: None,
        created_at: 4_000_000_000_000,
    };
    let dup = rec(
        1,
        "b",
        10,
        0,
        Change::NodeCreate(Uuid::from_u128(LOSER), create),
    );
    r.apply(&[dup]).await.unwrap();
    let svc = service(&r, &blobs).await;
    Fx {
        node: out.nodes[0].handle.clone(),
        doc: out.document.unwrap().handle,
        r,
        svc,
        blobs,
    }
}

async fn attach(f: &Fx, owner: Uuid, bytes: &[u8]) -> String {
    let sha = sha_of(bytes);
    f.blobs.put(&sha, bytes).unwrap();
    let blob = BlobCreate {
        v: PAYLOAD_V,
        sha256: sha.clone(),
        mime: "image/png".into(),
        size: bytes.len() as i64,
        created_at: 20,
    };
    let add = AttachmentAdd {
        v: PAYLOAD_V,
        owner: AttachmentOwner::Node,
        blob_sha256: sha.clone(),
        caption: Some("a photo".into()),
        created_at: 21,
    };
    f.r.apply(&[
        rec(2, "b", 20, 0, Change::BlobCreate(blob_id(&sha), blob)),
        rec(3, "b", 21, 0, Change::AttachmentAdd(owner, add)),
    ])
    .await
    .unwrap();
    sha
}

async fn forget_preview(f: &Fx, handle: &str, with_docs: bool) -> ForgetPreview {
    preview(f.svc.forget(req(handle, with_docs, None)).await.unwrap())
}

#[tokio::test]
async fn preview_lists_counts_docs_and_backups() {
    let f = fx().await;
    let backups = f.blobs.root().parent().unwrap().join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    std::fs::write(backups.join("one.db"), b"x").unwrap();
    std::fs::write(backups.join("two.db"), b"x").unwrap();
    let p = forget_preview(&f, &f.node, false).await;
    assert_ne!(p.target_id, Uuid::from_u128(LOSER));
    attach(&f, p.target_id, b"\x89PNG one").await;
    let p = forget_preview(&f, &f.node, false).await;
    assert_eq!(p.label, "Zorvak Telemar [Person]");
    assert_eq!((p.merged, p.aliases, p.links, p.attachments), (1, 1, 1, 1));
    assert_eq!(p.backups, 2);
    assert_eq!(p.documents.len(), 1);
    assert_eq!(p.documents[0].handle, f.doc);
    assert!(p.documents[0].first_line.starts_with("Met Zorvak"));
    let d = forget_preview(&f, &f.doc, false).await;
    assert!(d.documents.is_empty());
}

#[tokio::test]
async fn forget_self_refused() {
    let f = fx().await;
    let out = f
        .r
        .remember(json!({"text": "I wrote a note.", "entities": [{"type": "Self", "name": "Me"}]}))
        .await;
    let handle = out.nodes[0].handle.clone();
    let err = f.svc.forget(req(&handle, false, None)).await.unwrap_err();
    assert_eq!(code_of(err), ErrorCode::NotForgettable);
}

#[tokio::test]
async fn confirm_mismatch_is_changed() {
    let f = fx().await;
    let err = f
        .svc
        .forget(req(&f.node, false, Some(Uuid::from_u128(LOSER))))
        .await
        .unwrap_err();
    assert_eq!(code_of(err), ErrorCode::Changed);
    assert!(
        f.r.storage
            .redacted_ids(RedactTarget::Node)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn done(f: &Fx, handle: &str, with_docs: bool) -> hippocampus::schemas::ForgetDone {
    let p = forget_preview(f, handle, with_docs).await;
    match f
        .svc
        .forget(req(handle, with_docs, Some(p.target_id)))
        .await
        .unwrap()
    {
        ForgetResponse::Done(d) => d,
        ForgetResponse::Preview(_) => panic!("expected done"),
    }
}

#[tokio::test]
async fn forget_emits_one_redact_per_member_unpushed() {
    let f = fx().await;
    let p = forget_preview(&f, &f.node, false).await;
    let sha = attach(&f, p.target_id, b"\x89PNG two").await;
    let before = f.r.storage.pending_count().await.unwrap();
    let d = done(&f, &f.node, false).await;
    assert_eq!(d.redacted, 2);
    assert_eq!(d.purge, PurgeName::Done);
    let pending = f.r.storage.pending_changes(10_000).await.unwrap();
    let redacts: Vec<_> = pending
        .iter()
        .filter(|c| matches!(c.record.change, Change::Redact(..)))
        .collect();
    assert_eq!(redacts.len(), 2);
    assert_eq!(redacts[0].record.change.entity_id(), Uuid::from_u128(LOSER));
    assert_eq!(redacts[1].record.change.entity_id(), p.target_id);
    for c in &redacts {
        let json = c.record.change.payload_json().unwrap();
        assert!(json.contains("\"v\":2"), "{json}");
    }
    assert!(f.r.storage.pending_count().await.unwrap() >= before + 2);
    assert!(!f.blobs.has(&sha).unwrap());
    let nodes =
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM nodes WHERE name LIKE 'Zorvak%'");
    let pool = f.r.pool().await;
    assert_eq!(nodes.fetch_one(&pool).await.unwrap(), 0);
}

#[tokio::test]
async fn with_documents_redacts_listed_docs() {
    let f = fx().await;
    let d = done(&f, &f.node, true).await;
    assert_eq!(d.redacted, 3);
    let err = f
        .svc
        .read(ReadInput {
            handle: f.doc.clone(),
            offset: None,
        })
        .await
        .unwrap_err();
    assert_eq!(code_of(err), ErrorCode::Forgotten);
    let kept = fx().await;
    done(&kept, &kept.node, false).await;
    let page = kept
        .svc
        .read(ReadInput {
            handle: kept.doc.clone(),
            offset: None,
        })
        .await;
    assert!(page.is_ok());
}

#[tokio::test]
async fn read_forgotten_node_and_doc() {
    let f = fx().await;
    done(&f, &f.node, true).await;
    for h in [&f.node, &f.doc] {
        let err = f
            .svc
            .read(ReadInput {
                handle: h.clone(),
                offset: None,
            })
            .await
            .unwrap_err();
        assert_eq!(code_of(err), ErrorCode::Forgotten);
        let again = f.svc.forget(req(h, false, None)).await.unwrap_err();
        assert_eq!(code_of(again), ErrorCode::Forgotten);
    }
    for h in ["n:zzzzzzz", "d:zzzzzzz"] {
        let err = f
            .svc
            .read(ReadInput {
                handle: h.into(),
                offset: None,
            })
            .await
            .unwrap_err();
        assert_eq!(code_of(err), ErrorCode::UnknownHandle);
    }
    let storage: Arc<dyn Storage> = f.r.storage.clone();
    let recall = RecallService::open(storage, Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let out = recall
        .recall(RecallInput {
            query: "Zorvak Telemar pier".into(),
            focus: vec![],
            max_chars: None,
        })
        .await
        .unwrap();
    assert!(out.nodes.iter().all(|n| !n.name.contains("Zorvak")));
    assert!(out.docs.is_empty());
}

#[tokio::test]
async fn remember_forgotten_text_refused() {
    let f = fx().await;
    done(&f, &f.doc, false).await;
    let again = serde_json::from_value(json!({"text": TEXT})).unwrap();
    let err = f.svc.remember(again, "test").await.unwrap_err();
    assert_eq!(code_of(err), ErrorCode::Forgotten);
    let pool = f.r.pool().await;
    let live: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM changes WHERE entity = 'document' AND op = 'create' AND payload <> 'null'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(live, 0);
    let b = Replica::open().await;
    let log: Vec<_> =
        f.r.log_after(0)
            .await
            .into_iter()
            .map(|c| c.record)
            .collect();
    b.apply(&log).await.unwrap();
    let pool_b = b.pool().await;
    let docs: i64 = sqlx::query_scalar("SELECT count(*) FROM documents")
        .fetch_one(&pool_b)
        .await
        .unwrap();
    assert_eq!(docs, 0);
}

#[tokio::test]
async fn forget_survivor_includes_manual_losers() {
    let f = fx().await;
    let before = forget_preview(&f, &f.node, false).await;
    let manual = Uuid::from_u128(901);
    let create = NodeCreate {
        v: PAYLOAD_V,
        node_type: NodeType::Person,
        name: "Telemar Z".into(),
        summary: None,
        created_at: 4_000_000_000_001,
    };
    let merge = NodeMerge {
        v: PAYLOAD_V,
        survivor_id: before.target_id,
    };
    f.r.apply(&[
        rec(10, "b", 30, 0, Change::NodeCreate(manual, create)),
        rec(11, "b", 31, 0, Change::NodeMerge(manual, merge)),
    ])
    .await
    .unwrap();
    let p = forget_preview(&f, &f.node, false).await;
    assert_eq!((p.merged, p.target_id), (2, before.target_id));
    let d = done(&f, &f.node, false).await;
    assert_eq!(d.redacted, 3);
    let pending = f.r.storage.pending_changes(10_000).await.unwrap();
    let redacted: Vec<Uuid> = pending
        .iter()
        .filter(|c| matches!(c.record.change, Change::Redact(..)))
        .map(|c| c.record.change.entity_id())
        .collect();
    assert_eq!(redacted.len(), 3);
    assert!(redacted.contains(&manual));
    assert_eq!(redacted.last(), Some(&p.target_id));
    let pool = f.r.pool().await;
    let left = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM nodes WHERE deleted_at IS NULL");
    assert_eq!(left.fetch_one(&pool).await.unwrap(), 1);
}

mod conversation {
    use hippocampus::schemas::{
        ConversationPreview, ForgetConversationRequest, ForgetConversationResponse,
    };
    use hippocampus::services::Captured;

    use super::*;

    const SESSION: &str = "7f1d2c3b-0a4e-4c5d-9e8f-112233445566";

    fn raw(session: &str, n: usize) -> Vec<u8> {
        let mut out = String::new();
        for i in 0..=n {
            out += &format!(
                "{{\"type\":\"user\",\"message\":{{\"content\":\"Invented line {i} about Pia Lund\"}},\"sessionId\":\"{session}\",\"timestamp\":\"2026-01-02T10:00:0{i}.000Z\"}}\n"
            );
            out += &format!(
                "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"Reply {i}\"}}]}},\"timestamp\":\"2026-01-02T10:00:0{i}.500Z\"}}\n"
            );
        }
        out.into_bytes()
    }

    async fn capture(svc: &MemoryService, session: &str, n: usize) {
        svc.capture(Captured {
            session_id: session.into(),
            project: None,
            raw: raw(session, n),
        })
        .await
        .unwrap();
    }

    fn creq(session: &str, confirm: Option<Uuid>) -> ForgetConversationRequest {
        ForgetConversationRequest {
            v: 1,
            session: session.into(),
            confirm,
        }
    }

    async fn conv_preview(svc: &MemoryService, session: &str) -> ConversationPreview {
        match svc.forget_conversation(creq(session, None)).await.unwrap() {
            ForgetConversationResponse::Preview(p) => p,
            ForgetConversationResponse::Done(_) => panic!("expected preview"),
        }
    }

    async fn rows(r: &Replica, sql: &'static str) -> i64 {
        let pool = r.pool().await;
        let n: i64 = sqlx::query_scalar(sql).fetch_one(&pool).await.unwrap();
        pool.close().await;
        n
    }

    #[tokio::test]
    async fn forget_conversation_preview_then_done() {
        let f = fx().await;
        capture(&f.svc, SESSION, 0).await;
        capture(&f.svc, SESSION, 1).await;
        let p = conv_preview(&f.svc, &SESSION[..8]).await;
        assert_eq!((p.raw_blobs, p.external_id.as_str()), (2, SESSION));
        assert_eq!(f.blobs.list().unwrap().len(), 2);
        let out = f
            .svc
            .forget_conversation(creq(SESSION, Some(p.target_id)))
            .await
            .unwrap();
        assert!(matches!(out, ForgetConversationResponse::Done(_)));
        assert_eq!(rows(&f.r, "SELECT count(*) FROM conversations").await, 0);
        assert_eq!(rows(&f.r, "SELECT count(*) FROM blobs").await, 0);
        assert!(f.blobs.list().unwrap().is_empty());
        assert!(!f.r.storage.purge_pending().await.unwrap());
    }

    #[tokio::test]
    async fn forget_conversation_prefix_rules() {
        let f = fx().await;
        for i in 0..7 {
            capture(&f.svc, &format!("abcdefgh-{i}"), 0).await;
        }
        let code = |e: ServiceError| code_of(e);
        let err = f
            .svc
            .forget_conversation(creq("abcdefg", None))
            .await
            .unwrap_err();
        assert_eq!(code(err), ErrorCode::InvalidHandle);
        let err = f
            .svc
            .forget_conversation(creq("abcdefgh", None))
            .await
            .unwrap_err();
        let ServiceError::Invalid(issues) = &err else {
            panic!("expected invalid")
        };
        assert_eq!(issues[0].code, ErrorCode::AmbiguousHandle);
        assert_eq!(issues[0].message.matches("claude-code").count(), 5);
        let err = f
            .svc
            .forget_conversation(creq("zzzzzzzz", None))
            .await
            .unwrap_err();
        assert_eq!(code(err), ErrorCode::UnknownHandle);
    }

    #[tokio::test]
    async fn forget_conversation_again_is_forgotten() {
        let f = fx().await;
        capture(&f.svc, SESSION, 0).await;
        let p = conv_preview(&f.svc, SESSION).await;
        f.svc
            .forget_conversation(creq(SESSION, Some(p.target_id)))
            .await
            .unwrap();
        let err = f
            .svc
            .forget_conversation(creq(SESSION, None))
            .await
            .unwrap_err();
        assert_eq!(code_of(err), ErrorCode::Forgotten);
    }

    #[tokio::test]
    async fn forget_conversation_confirm_mismatch_is_changed() {
        let f = fx().await;
        capture(&f.svc, SESSION, 0).await;
        let err = f
            .svc
            .forget_conversation(creq(SESSION, Some(Uuid::from_u128(LOSER))))
            .await
            .unwrap_err();
        assert_eq!(code_of(err), ErrorCode::Changed);
        assert_eq!(rows(&f.r, "SELECT count(*) FROM conversations").await, 1);
    }
}
