mod replica;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use hippocampus::cli::logging::log_filter;
use hippocampus::domain::change::{AttachmentAdd, BlobCreate, PAYLOAD_V};
use hippocampus::domain::{AttachmentOwner, Change, ErrorCode, NodeType, blob_id};
use hippocampus::schemas::{
    ForgetRequest, MergePair, MergePreview, MergeRequest, MergeResponse, ReadInput, ReadOutput,
};
use hippocampus::services::ServiceError;
use replica::{Replica, rec};
use serde_json::json;
use tracing::Level;
use tracing_subscriber::layer::SubscriberExt;

const BLOB: &str = "0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f";

struct Fx {
    r: Replica,
    pottery: String,
    ceramics: String,
    ivo: String,
}

async fn pause() {
    tokio::time::sleep(Duration::from_millis(5)).await;
}

async fn fx() -> Fx {
    capture_logs();
    let r = Replica::open().await;
    let first = r
        .remember(json!({
            "text": "Invented note about Pottery.",
            "entities": [{"type": "Theme", "name": "Pottery"}]
        }))
        .await;
    pause().await;
    let second = r
        .remember(json!({
            "text": "Invented note about Ceramics and Ivo Lind.",
            "entities": [
                {"type": "Theme", "name": "Ceramics", "aliases": ["ceramica"]},
                {"type": "Person", "name": "Ivo Lind"},
                {"type": "Theme", "name": "Pottery"}
            ],
            "links": [
                {"from": "Ceramics", "type": "related_to", "to": "Ivo Lind", "note": "teaches"},
                {"from": "Ceramics", "type": "related_to", "to": "Pottery"}
            ]
        }))
        .await;
    Fx {
        pottery: first.nodes[0].handle.clone(),
        ceramics: second.nodes[0].handle.clone(),
        ivo: second.nodes[1].handle.clone(),
        r,
    }
}

fn req(a: &str, b: &str, confirm: Option<MergePair>) -> MergeRequest {
    MergeRequest {
        v: 1,
        a: a.into(),
        b: b.into(),
        confirm,
    }
}

fn preview(r: MergeResponse) -> MergePreview {
    match r {
        MergeResponse::Preview(p) => p,
        other => panic!("expected preview, got {other:?}"),
    }
}

fn code_of(e: ServiceError) -> ErrorCode {
    match e {
        ServiceError::Invalid(issues) => issues[0].code,
        ServiceError::Storage(e) => panic!("storage error {e}"),
    }
}

async fn preview_of(f: &Fx, a: &str, b: &str) -> MergePreview {
    preview(f.r.memory.merge(req(a, b, None)).await.unwrap())
}

async fn confirm(f: &Fx, a: &str, b: &str) -> MergeResponse {
    let p = preview_of(f, a, b).await;
    f.r.memory.merge(req(a, b, Some(p.pair))).await.unwrap()
}

async fn count(f: &Fx, sql: &'static str) -> i64 {
    let pool = f.r.pool().await;
    let n = sqlx::query_scalar(sql).fetch_one(&pool).await.unwrap();
    pool.close().await;
    n
}

#[tokio::test]
async fn preview_counts_aliases_links_docs_attachments_self_links() {
    let f = fx().await;
    let first = preview_of(&f, &f.pottery, &f.ceramics).await;
    let blob = BlobCreate {
        v: PAYLOAD_V,
        sha256: BLOB.into(),
        mime: "image/png".into(),
        size: 4,
        created_at: 20,
    };
    let add = AttachmentAdd {
        v: PAYLOAD_V,
        owner: AttachmentOwner::Node,
        blob_sha256: BLOB.into(),
        caption: None,
        created_at: 21,
    };
    f.r.apply(&[
        rec(900, "b", 20, 0, Change::BlobCreate(blob_id(BLOB), blob)),
        rec(
            901,
            "b",
            21,
            0,
            Change::AttachmentAdd(first.pair.loser, add),
        ),
    ])
    .await
    .unwrap();
    let p = preview_of(&f, &f.ceramics, &f.pottery).await;
    assert_eq!(p.pair, first.pair);
    assert_eq!(
        (p.survivor.name.as_str(), p.loser.name.as_str()),
        ("Pottery", "Ceramics")
    );
    assert_eq!(
        (p.aliases, p.links, p.documents, p.attachments, p.self_links),
        (2, 1, 1, 1, 1)
    );
}

#[tokio::test]
async fn confirm_writes_one_merge_row_unpushed() {
    let f = fx().await;
    let before = count(&f, "SELECT count(*) FROM changes").await;
    let MergeResponse::Done(done) = confirm(&f, &f.ceramics, &f.pottery).await else {
        panic!("expected done");
    };
    assert_eq!(done.survivor, f.pottery);
    assert_eq!(count(&f, "SELECT count(*) FROM changes").await, before + 1);
    let rows = "SELECT count(*) FROM changes WHERE entity = 'node' AND op = 'merge' AND pushed = 0";
    assert_eq!(count(&f, rows).await, 1);
    let live = "SELECT count(*) FROM nodes WHERE deleted_at IS NULL";
    assert_eq!(count(&f, live).await, 2);
    let redirects = "SELECT count(*) FROM node_redirects";
    assert_eq!(count(&f, redirects).await, 1);
}

#[tokio::test]
async fn confirm_mismatch_is_changed() {
    let f = fx().await;
    let p = preview_of(&f, &f.ceramics, &f.pottery).await;
    let wrong = MergePair {
        survivor: p.pair.loser,
        loser: p.pair.survivor,
    };
    let err =
        f.r.memory
            .merge(req(&f.ceramics, &f.pottery, Some(wrong)))
            .await
            .unwrap_err();
    assert_eq!(code_of(err), ErrorCode::Changed);
    let merges = "SELECT count(*) FROM changes WHERE op = 'merge'";
    assert_eq!(count(&f, merges).await, 0);
}

#[tokio::test]
async fn already_merged_is_noop() {
    let f = fx().await;
    confirm(&f, &f.ceramics, &f.pottery).await;
    let before = count(&f, "SELECT count(*) FROM changes").await;
    let again =
        f.r.memory
            .merge(req(&f.ceramics, &f.pottery, None))
            .await
            .unwrap();
    let MergeResponse::Already(done) = again else {
        panic!("expected already");
    };
    assert_eq!(done.survivor, f.pottery);
    assert_eq!(count(&f, "SELECT count(*) FROM changes").await, before);
}

#[tokio::test]
async fn same_handle_is_same_node() {
    let f = fx().await;
    let err =
        f.r.memory
            .merge(req(&f.pottery, &f.pottery, None))
            .await
            .unwrap_err();
    assert_eq!(code_of(err), ErrorCode::SameNode);
}

#[tokio::test]
async fn self_not_mergeable() {
    let f = fx().await;
    let out =
        f.r.remember(json!({
            "text": "Invented note about me.",
            "entities": [{"type": "Self", "name": "Me"}]
        }))
        .await;
    let me = &out.nodes[0].handle;
    let err =
        f.r.memory
            .merge(req(me, &f.pottery, None))
            .await
            .unwrap_err();
    assert_eq!(code_of(err), ErrorCode::NotMergeable);
}

#[tokio::test]
async fn document_handle_invalid() {
    let f = fx().await;
    let out =
        f.r.remember(json!({"text": "Another invented note about kites."}))
            .await;
    let doc = out.document.unwrap().handle;
    let err =
        f.r.memory
            .merge(req(&doc, &f.pottery, None))
            .await
            .unwrap_err();
    assert_eq!(code_of(err), ErrorCode::InvalidHandle);
}

#[tokio::test]
async fn forgotten_handle_gone() {
    let f = fx().await;
    let forget = |confirm| ForgetRequest {
        v: 1,
        handle: f.ivo.clone(),
        with_documents: false,
        confirm,
    };
    let hippocampus::schemas::ForgetResponse::Preview(p) =
        f.r.memory.forget(forget(None)).await.unwrap()
    else {
        panic!("expected preview");
    };
    f.r.memory.forget(forget(Some(p.target_id))).await.unwrap();
    let err =
        f.r.memory
            .merge(req(&f.ivo, &f.pottery, None))
            .await
            .unwrap_err();
    assert_eq!(code_of(err), ErrorCode::Forgotten);
}

#[tokio::test]
async fn cross_type_allowed_survivor_keeps_type() {
    let f = fx().await;
    let p = preview_of(&f, &f.ivo, &f.pottery).await;
    assert_eq!(p.survivor.node_type, NodeType::Theme);
    assert_eq!(p.loser.node_type, NodeType::Person);
    f.r.memory
        .merge(req(&f.ivo, &f.pottery, Some(p.pair)))
        .await
        .unwrap();
    let out =
        f.r.memory
            .read(ReadInput {
                handle: f.ivo.clone(),
                offset: None,
            })
            .await
            .unwrap();
    let ReadOutput::Node(card) = out else {
        panic!("expected node card");
    };
    assert_eq!(
        (card.name.as_str(), card.node_type),
        ("Pottery", NodeType::Theme)
    );
}

#[tokio::test]
async fn read_loser_handle_returns_survivor_card() {
    let f = fx().await;
    confirm(&f, &f.ceramics, &f.pottery).await;
    let out =
        f.r.memory
            .read(ReadInput {
                handle: f.ceramics.clone(),
                offset: None,
            })
            .await
            .unwrap();
    let ReadOutput::Node(card) = out else {
        panic!("expected node card");
    };
    assert_eq!(card.name, "Pottery");
    assert!(card.aliases.iter().any(|a| a == "Ceramics"));
}

#[tokio::test]
async fn remember_by_loser_name_resolves_to_survivor() {
    let f = fx().await;
    confirm(&f, &f.ceramics, &f.pottery).await;
    let out =
        f.r.remember(json!({
            "text": "Invented follow-up on Ceramics.",
            "entities": [{"type": "Theme", "name": "Ceramics"}]
        }))
        .await;
    assert_eq!(out.nodes[0].handle, f.pottery);
}

static LOGS: OnceLock<Buf> = OnceLock::new();

#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Buf {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn capture_logs() -> &'static Buf {
    LOGS.get_or_init(|| {
        let buf = Buf::default();
        let writer = buf.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish()
            .with(log_filter(Level::TRACE));
        let _ = tracing::subscriber::set_global_default(subscriber);
        buf
    })
}

#[tokio::test]
async fn merge_logs_carry_no_names() {
    let buf = capture_logs();
    let f = fx().await;
    confirm(&f, &f.ceramics, &f.pottery).await;
    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    let line = logs
        .lines()
        .find(|l| l.ends_with(" merge") || l.contains(" merge"))
        .unwrap_or("");
    assert!(
        line.contains("members=2") && line.contains("elapsed_ms"),
        "{logs}"
    );
    for secret in [
        "Pottery",
        "Ceramics",
        "ceramica",
        "Ivo",
        &f.pottery,
        &f.ceramics,
    ] {
        assert!(!logs.contains(secret), "{secret} leaked: {logs}");
    }
}
