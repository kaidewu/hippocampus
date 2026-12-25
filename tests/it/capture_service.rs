use crate::replica;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hippocampus::domain::change::{ConversationSet, PAYLOAD_V};
use hippocampus::domain::transcript::CLIENT;
use hippocampus::domain::{Change, conversation_id};
use hippocampus::schemas::{
    CAPTURE_V, CaptureSpool, ForgetConversationRequest, ForgetConversationResponse, RecallInput,
};
use hippocampus::services::{
    CaptureOutcome, CaptureService, Captured, MemoryService, RecallService, SemanticService,
};
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use replica::{Replica, rec};
use sqlx::Row;

const SESSION: &str = "7f1d2c3b-0a4e-4c5d-9e8f-112233445566";
const CANARY: &str = "zqxkanarywombat";

struct Fx {
    r: Replica,
    svc: Arc<MemoryService>,
    blobs: BlobStore,
    cap: Arc<CaptureService>,
    spool: PathBuf,
}

async fn fx() -> Fx {
    let r = Replica::open().await;
    let blobs = BlobStore::beside(&r.path);
    let storage: Arc<dyn Storage> = r.storage.clone();
    let svc = Arc::new(
        MemoryService::open(storage, Arc::new(SemanticService::off()))
            .await
            .unwrap()
            .with_blobs(blobs.clone()),
    );
    let spool = r.dir.path().join("capture");
    let cap = Arc::new(CaptureService::new(svc.clone(), spool.clone()));
    Fx {
        r,
        svc,
        blobs,
        cap,
        spool,
    }
}

fn line(kind: &str, text: &str, ts: &str) -> String {
    format!(
        "{{\"type\":\"{kind}\",\"message\":{{\"content\":\"{text}\"}},\"timestamp\":\"{ts}\"}}\n"
    )
}

fn transcript(extra: usize) -> Vec<u8> {
    let mut out = String::from("{\"type\":\"custom-title\",\"customTitle\":\"Kite day\"}\n");
    out += &line(
        "user",
        &format!("Plan a kite day with Pia Lund {CANARY}"),
        "2026-01-02T10:00:00.000Z",
    );
    out += &line(
        "assistant",
        "Sure, Ivo Lind can help.",
        "2026-01-02T10:00:05.000Z",
    );
    for i in 0..extra {
        out += &line("user", &format!("more {i}"), "2026-01-02T11:00:00.000Z");
        out += &line(
            "assistant",
            &format!("reply {i}"),
            "2026-01-02T11:00:01.000Z",
        );
    }
    out.into_bytes()
}

fn captured(raw: Vec<u8>) -> Captured {
    Captured {
        session_id: SESSION.into(),
        project: Some("kites".into()),
        raw,
    }
}

async fn count(f: &Fx, sql: &'static str) -> i64 {
    let pool = f.r.pool().await;
    let n = sqlx::query(sql).fetch_one(&pool).await.unwrap().get(0);
    pool.close().await;
    n
}

async fn row_text(f: &Fx) -> Vec<(String, Option<String>, String)> {
    let pool = f.r.pool().await;
    let rows = sqlx::query("SELECT text, raw_sha256, client FROM conversations")
        .fetch_all(&pool)
        .await
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect();
    pool.close().await;
    rows
}

fn write_spool(f: &Fx, file: &str, session: &str, path: &Path) {
    std::fs::create_dir_all(&f.spool).unwrap();
    let s = CaptureSpool {
        v: CAPTURE_V,
        session_id: session.into(),
        transcript_path: path.to_owned(),
        project: Some("kites".into()),
        queued_at_ms: 1,
    };
    std::fs::write(f.spool.join(file), serde_json::to_vec(&s).unwrap()).unwrap();
}

fn forget_req(session: &str, confirm: Option<uuid::Uuid>) -> ForgetConversationRequest {
    ForgetConversationRequest {
        v: 1,
        session: session.into(),
        confirm,
    }
}

async fn forget(f: &Fx) {
    let ForgetConversationResponse::Preview(p) = f
        .svc
        .forget_conversation(forget_req(SESSION, None))
        .await
        .unwrap()
    else {
        panic!("expected preview");
    };
    f.svc
        .forget_conversation(forget_req(SESSION, Some(p.target_id)))
        .await
        .unwrap();
}

#[tokio::test]
async fn capture_writes_row_blob_and_two_changes() {
    let f = fx().await;
    let raw = transcript(0);
    let out = f.svc.capture(captured(raw.clone())).await.unwrap();
    assert_eq!(out, CaptureOutcome::Captured { turns: 2 });
    assert_eq!(count(&f, "SELECT count(*) FROM changes").await, 2);
    assert_eq!(f.r.storage.pending_count().await.unwrap(), 2);
    let rows = row_text(&f).await;
    let sha = hippocampus::storage::blob::hex_digest(&raw);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1.as_deref(), Some(sha.as_str()));
    assert_eq!(rows[0].2, CLIENT);
    let pool = f.r.pool().await;
    let r =
        sqlx::query("SELECT msg_count, started_at, ended_at, title, project FROM conversations")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(r.get::<i64, _>(0), 2);
    assert_eq!(r.get::<i64, _>(2) - r.get::<i64, _>(1), 5000);
    assert_eq!(r.get::<String, _>(3), "Kite day");
    assert_eq!(r.get::<String, _>(4), "kites");
    pool.close().await;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(f.blobs.path(&sha).unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(std::fs::read(f.blobs.path(&sha).unwrap()).unwrap(), raw);
}

#[tokio::test]
async fn recapture_updates_not_duplicates() {
    let f = fx().await;
    f.svc.capture(captured(transcript(0))).await.unwrap();
    f.svc.capture(captured(transcript(1))).await.unwrap();
    assert_eq!(count(&f, "SELECT count(*) FROM conversations").await, 1);
    assert_eq!(count(&f, "SELECT count(*) FROM changes").await, 4);
    assert_eq!(count(&f, "SELECT count(*) FROM blobs").await, 2);
    assert!(row_text(&f).await[0].0.contains("reply 0"));
}

#[tokio::test]
async fn identical_recapture_writes_no_change() {
    let f = fx().await;
    f.svc.capture(captured(transcript(0))).await.unwrap();
    let out = f.svc.capture(captured(transcript(0))).await.unwrap();
    assert_eq!(out, CaptureOutcome::Unchanged);
    assert_eq!(count(&f, "SELECT count(*) FROM changes").await, 2);
}

#[tokio::test]
async fn empty_session_stores_nothing() {
    let f = fx().await;
    let raw = b"{\"type\":\"mode\"}\nnot json\n".to_vec();
    assert_eq!(
        f.svc.capture(captured(raw)).await.unwrap(),
        CaptureOutcome::Empty
    );
    assert_eq!(count(&f, "SELECT count(*) FROM changes").await, 0);
    assert_eq!(count(&f, "SELECT count(*) FROM conversations").await, 0);
    assert!(f.blobs.list().unwrap().is_empty());
}

#[tokio::test]
async fn recapture_after_forget_is_refused() {
    let f = fx().await;
    f.svc.capture(captured(transcript(0))).await.unwrap();
    forget(&f).await;
    let changes = count(&f, "SELECT count(*) FROM changes").await;
    let out = f.svc.capture(captured(transcript(2))).await.unwrap();
    assert_eq!(out, CaptureOutcome::Forgotten);
    assert_eq!(count(&f, "SELECT count(*) FROM conversations").await, 0);
    assert_eq!(count(&f, "SELECT count(*) FROM changes").await, changes);
    assert!(f.blobs.list().unwrap().is_empty());
}

#[tokio::test]
async fn capture_overwrites_migrated_row() {
    let f = fx().await;
    let set = ConversationSet {
        v: PAYLOAD_V,
        client: CLIENT.into(),
        external_id: SESSION.into(),
        title: "Old".into(),
        text: "### 🧑 Pia\n\nold markdown".into(),
        project: None,
        started_at: Some(1),
        ended_at: Some(2),
        msg_count: Some(1),
        raw_sha256: None,
        created_at: 1,
    };
    let id = conversation_id(CLIENT, SESSION);
    f.r.apply(&[rec(1, "m", 5, 0, Change::ConversationSet(id, set))])
        .await
        .unwrap();
    f.svc.capture(captured(transcript(0))).await.unwrap();
    let rows = row_text(&f).await;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].0.contains("### 🧑 User") && !rows[0].0.contains("old markdown"));
    assert!(rows[0].1.is_some());
}

#[tokio::test]
async fn oversized_raw_is_omitted() {
    let f = fx().await;
    let unit = line("user", &"x".repeat(1000), "2026-01-02T10:00:00.000Z");
    let mut raw = Vec::with_capacity(64 * 1024 * 1024 + unit.len());
    while raw.len() <= 64 * 1024 * 1024 {
        raw.extend_from_slice(unit.as_bytes());
    }
    f.svc.capture(captured(raw)).await.unwrap();
    let rows = row_text(&f).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, None);
    assert!(rows[0].0.ends_with("the raw JSONL is kept\n"));
    assert!(f.blobs.list().unwrap().is_empty());
    assert_eq!(count(&f, "SELECT count(*) FROM blobs").await, 0);
}

#[tokio::test]
async fn captured_conversation_not_recalled() {
    let f = fx().await;
    f.svc.capture(captured(transcript(0))).await.unwrap();
    let storage: Arc<dyn Storage> = f.r.storage.clone();
    let recall = RecallService::open(storage, Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RecallInput = serde_json::from_value(serde_json::json!({"query": CANARY})).unwrap();
    let out = recall.recall(input).await.unwrap();
    assert!(!format!("{out:?}").contains(CANARY));
    let brief = f.svc.brief().await.unwrap();
    assert!(!format!("{brief:?}").contains(CANARY));
    let terms = vec![CANARY.to_owned()];
    assert!(f.r.storage.fts_nodes(&terms, 10).await.unwrap().is_empty());
    assert!(
        f.r.storage
            .fts_documents(&terms, 10)
            .await
            .unwrap()
            .is_empty()
    );
}

fn put_transcript(f: &Fx, name: &str, raw: &[u8]) -> PathBuf {
    let path = f.r.dir.path().join(format!("{name}.jsonl"));
    std::fs::write(&path, raw).unwrap();
    path
}

fn spool_files(f: &Fx) -> usize {
    std::fs::read_dir(&f.spool).map_or(0, |d| d.count())
}

#[tokio::test]
async fn drain_processes_and_removes_spool() {
    let f = fx().await;
    let path = put_transcript(&f, SESSION, &transcript(0));
    write_spool(&f, &format!("{SESSION}.json"), SESSION, &path);
    assert_eq!(f.cap.queued(), 1);
    let report = f.cap.drain().await;
    assert_eq!((report.captured, report.dropped, report.kept), (1, 0, 0));
    assert_eq!(spool_files(&f), 0);
    assert_eq!(count(&f, "SELECT count(*) FROM conversations").await, 1);
    assert_eq!(f.cap.drain().await, Default::default());
}

#[tokio::test]
async fn drain_drops_traversal_and_stem_mismatch() {
    let f = fx().await;
    let raw = transcript(0);
    let good = put_transcript(&f, SESSION, &raw);
    write_spool(&f, "a.json", "../x", &good);
    let other = put_transcript(&f, "other", &raw);
    write_spool(&f, &format!("{SESSION}.json"), SESSION, &other);
    write_spool(&f, "b.json", "b", Path::new("relative/b.jsonl"));
    let dir = f.r.dir.path().join("d");
    std::fs::create_dir_all(&dir).unwrap();
    write_spool(&f, "d.json", "d", &dir);
    let report = f.cap.drain().await;
    assert_eq!((report.captured, report.dropped), (0, 4));
    assert_eq!(count(&f, "SELECT count(*) FROM conversations").await, 0);
    assert_eq!(spool_files(&f), 0);
}

#[tokio::test]
async fn drain_drops_relative_transcript_path_that_exists() {
    let f = fx().await;
    write_spool(
        &f,
        "kite-day.json",
        "kite-day",
        Path::new("tests/fixtures/transcript/kite-day.jsonl"),
    );
    let report = f.cap.drain().await;
    assert_eq!((report.captured, report.dropped), (0, 1));
    assert_eq!(count(&f, "SELECT count(*) FROM conversations").await, 0);
    assert_eq!(spool_files(&f), 0);
}

#[tokio::test]
async fn identical_raw_in_two_sessions_gives_two_rows() {
    let f = fx().await;
    let raw = transcript(0);
    f.svc.capture(captured(raw.clone())).await.unwrap();
    let other = Captured {
        session_id: "11111111-2222-4333-8444-555566667777".into(),
        project: Some("kites".into()),
        raw,
    };
    let out = f.svc.capture(other).await.unwrap();
    assert!(matches!(out, CaptureOutcome::Captured { .. }));
    assert_eq!(count(&f, "SELECT count(*) FROM conversations").await, 2);
    assert_eq!(count(&f, "SELECT count(*) FROM blobs").await, 1);
    assert_eq!(
        count(&f, "SELECT count(*) FROM changes WHERE entity = 'blob'").await,
        1
    );
}

#[tokio::test]
async fn drain_drops_invalid_id_even_when_names_agree() {
    let f = fx().await;
    let path = put_transcript(&f, "a.b", &transcript(0));
    write_spool(&f, "a.b.json", "a.b", &path);
    let report = f.cap.drain().await;
    assert_eq!((report.captured, report.dropped), (0, 1));
    assert_eq!(count(&f, "SELECT count(*) FROM conversations").await, 0);
}

#[tokio::test]
async fn drain_drops_missing_transcript() {
    let f = fx().await;
    write_spool(
        &f,
        &format!("{SESSION}.json"),
        SESSION,
        &f.r.dir.path().join(format!("{SESSION}.jsonl")),
    );
    assert_eq!(f.cap.drain().await.dropped, 1);
    assert_eq!(spool_files(&f), 0);
}

#[tokio::test]
async fn storage_error_keeps_spool() {
    let f = fx().await;
    let path = put_transcript(&f, SESSION, &transcript(0));
    write_spool(&f, &format!("{SESSION}.json"), SESSION, &path);
    f.r.storage.close().await;
    let report = f.cap.drain().await;
    assert_eq!((report.captured, report.kept), (0, 1));
    assert_eq!(spool_files(&f), 1);
}

#[tokio::test]
async fn newer_spool_written_during_capture_survives() {
    let f = fx().await;
    let path = put_transcript(&f, SESSION, &transcript(0));
    let name = format!("{SESSION}.json");
    write_spool(&f, &name, SESSION, &path);
    let hold = f.r.storage.begin_write().await.unwrap();
    let cap = f.cap.clone();
    let task = tokio::spawn(async move { cap.drain().await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let rewritten = CaptureSpool {
        v: CAPTURE_V,
        session_id: SESSION.into(),
        transcript_path: path,
        project: Some("kites".into()),
        queued_at_ms: 2,
    };
    std::fs::write(f.spool.join(&name), serde_json::to_vec(&rewritten).unwrap()).unwrap();
    drop(hold);
    assert_eq!(task.await.unwrap().captured, 1);
    let kept: CaptureSpool =
        serde_json::from_slice(&std::fs::read(f.spool.join(&name)).unwrap()).unwrap();
    assert_eq!(kept.queued_at_ms, 2);
}

#[tokio::test]
async fn drains_serialize() {
    let f = fx().await;
    let path = put_transcript(&f, SESSION, &transcript(0));
    write_spool(&f, &format!("{SESSION}.json"), SESSION, &path);
    let (a, b) = tokio::join!(f.cap.drain(), f.cap.drain());
    assert_eq!(a.captured + b.captured, 1);
    assert_eq!(a.dropped + b.dropped, 0);
    assert_eq!(count(&f, "SELECT count(*) FROM changes").await, 2);
}
