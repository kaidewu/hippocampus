mod agentk_fixture;
mod common;

use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use common::{call, mcp_client, raw_request, spawn_service, spawn_service_with, text_of};
use hippocampus::api::auth::{Access, TokenDigest, generate_token};
use hippocampus::cli::logging::log_filter;
use hippocampus::cli::migrate::report_text;
use hippocampus::domain::EnglishCheck;
use hippocampus::recall::chunk::index_version;
use hippocampus::recall::filter::SearchFilter;
use hippocampus::recall::{EmbeddingEngine, ModelManager};
use hippocampus::schemas::{
    ActivityParams, CAPTURE_V, CaptureSpool, ForgetConversationRequest, ForgetConversationResponse,
    ForgetRequest, ForgetResponse, ReadInput, RecallInput, RelationSource, RememberInput,
};
use hippocampus::services::migrate::{plan, read_agent_k};
use hippocampus::services::{
    CaptureService, Indexer, LibraryService, MemoryService, RecallService, SemanticService,
};
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{
    DateSort, DocListFilter, NewConversation, NodeListFilter, NodeSort, PageAt, PageKey, Storage,
};
use rmcp::model::CallToolRequestParams;
use serde_json::json;
use sqlx::ConnectOptions;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use tracing::Level;
use tracing_subscriber::layer::SubscriberExt;
use uuid::Uuid;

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

fn canary() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    format!("zqcanary{:06}", nanos % 1_000_000)
}

#[tokio::test(flavor = "current_thread")]
async fn logs_never_carry_user_content() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "logger").await;

    let ok = call(
        &client,
        "remember",
        json!({
            "text": format!("Met Bea Soto at the lake, {c} was in the air."),
            "entities": [
                {"type": "Person", "name": format!("Bea {c}"), "aliases": [format!("alias {c}")], "summary": format!("A friend, {c}.")},
                {"type": "Place", "name": "The Lake"}
            ],
            "links": [{"from": format!("Bea {c}"), "type": "visits", "to": "The Lake", "note": format!("note {c}")}]
        }),
    )
    .await;
    assert_eq!(ok.is_error, Some(false), "{}", text_of(&ok));
    let line = text_of(&ok);
    let doc = line
        .split(" · ")
        .find_map(|p| p.strip_prefix("doc "))
        .and_then(|p| p.split_whitespace().next())
        .unwrap()
        .to_owned();
    let node = line
        .split(" · ")
        .find_map(|p| p.strip_prefix("nodes "))
        .and_then(|p| p.split_whitespace().next())
        .unwrap()
        .to_owned();

    let long = format!("Hoy fue un dia muy largo y tranquilo, {c}. ").repeat(60);
    let rejected = call(
        &client,
        "remember",
        json!({"text": "A day.", "entities": [{"type": "Theme", "name": "Rest", "summary": long}]}),
    )
    .await;
    assert_eq!(rejected.is_error, Some(true));

    let args = json!({"text": "x", "entities": [{"type": "Theme", "name": "Rest", "bogus": c}]});
    let bad = client
        .call_tool(
            CallToolRequestParams::new("remember")
                .with_arguments(args.as_object().unwrap().clone()),
        )
        .await;
    assert!(bad.is_err() || bad.unwrap().is_error == Some(true));

    call(&client, "read", json!({"handle": node})).await;
    call(&client, "read", json!({"handle": doc})).await;

    let persona = call(
        &client,
        "update_persona",
        json!({"section": "identity", "content": format!("A cook, {c}."), "base_rev": "0000000000000.00000"}),
    )
    .await;
    assert_eq!(persona.is_error, Some(false), "{}", text_of(&persona));
    call(&client, "brief", json!({})).await;
    call(&client, "read", json!({"handle": "p:identity"})).await;

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("remember"), "{logs}");
    assert!(logs.contains("remember rejected"), "{logs}");
    assert!(logs.contains("read"), "{logs}");
    assert!(logs.contains("update_persona"), "{logs}");
    assert!(logs.contains("brief"), "{logs}");
    assert!(!logs.contains("zqcanary"), "{logs}");
    assert!(!logs.contains("Bea"), "{logs}");
    assert!(!logs.contains("A cook"), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
async fn thread_status_logs_no_user_content() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "logger").await;
    let thread = format!("Roof {c}");
    call(
        &client,
        "remember",
        json!({"text": format!("It leaks, {c}."), "entities": [{"type": "OpenThread", "name": thread, "summary": format!("Leaks {c}.")}]}),
    )
    .await;
    for (name, is_error) in [(thread.clone(), false), (format!("Gutter {c}"), true)] {
        let result = call(
            &client,
            "remember",
            json!({"text": format!("Fixed, {c}."), "author": "user", "entities": [{"type": "OpenThread", "name": name, "status": "closed"}]}),
        )
        .await;
        assert_eq!(result.is_error, Some(is_error), "{}", text_of(&result));
    }

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("unknown_thread"), "{logs}");
    assert!(!logs.contains("zqcanary"), "{logs}");
    assert!(!logs.contains("Roof"), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
async fn recall_logs_counts_never_the_query() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "logger").await;
    call(
        &client,
        "remember",
        json!({"text": format!("Met Bea Soto, {c} was there."), "entities": [{"type": "Person", "name": "Bea Soto"}]}),
    )
    .await;
    let found = call(
        &client,
        "recall",
        json!({"query": format!("what about Bea Soto {c}")}),
    )
    .await;
    assert_eq!(found.is_error, Some(false));
    let focused = call(
        &client,
        "recall",
        json!({"query": "x", "focus": [format!("n:{c}")]}),
    )
    .await;
    assert_eq!(focused.is_error, Some(true));

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("recall"), "{logs}");
    assert!(!logs.contains("zqcanary"), "{logs}");
    assert!(!logs.contains("Bea"), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
async fn search_logs_counts_never_the_query() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let semantic = Arc::new(SemanticService::off());
    let memory = MemoryService::open(storage.clone(), semantic.clone())
        .await
        .unwrap();
    let recall = RecallService::open(storage, semantic).await.unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": format!("Met Bea Soto, {c} was there."),
        "entities": [{"type": "Person", "name": "Bea Soto"}]
    }))
    .unwrap();
    memory.remember(input, "invented-cli").await.unwrap();
    let filter = SearchFilter {
        client: Some(format!("client-{c}")),
        ..Default::default()
    };
    recall
        .search(&format!("what about Bea Soto {c}"), &filter)
        .await
        .unwrap();

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("search"), "{logs}");
    assert!(logs.contains("filters=1"), "{logs}");
    assert!(!logs.contains("zqcanary"), "{logs}");
    assert!(!logs.contains("Bea"), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
async fn rejected_token_is_never_logged() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let svc = spawn_service_with(dir.path(), |port| Access {
        token: Some(TokenDigest::of(&generate_token().unwrap())),
        ..Access::loopback(port)
    })
    .await;
    let host = format!("127.0.0.1:{}", svc.port);
    let (status, _, _) =
        raw_request(svc.addr, Some(&host), None, Some(&format!("Bearer {c}"))).await;
    assert_eq!(status, 401);

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("request rejected"), "{logs}");
    assert!(!logs.contains("zqcanary"), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
#[ignore]
async fn semantic_path_logs_never_carry_user_content() {
    let Ok(model_dir) = std::env::var("HIPPOCAMPUS_MODEL_DIR") else {
        return;
    };
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage = Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let paths = ModelManager::new(model_dir).verify().unwrap();
    let engine = Arc::new(EmbeddingEngine::load(&paths).unwrap());
    let version = index_version();
    let semantic = Arc::new(
        SemanticService::open(storage.as_ref(), Some(engine), &version)
            .await
            .unwrap(),
    );
    let memory = MemoryService::open(storage.clone(), semantic.clone())
        .await
        .unwrap();
    let recall = RecallService::open(storage.clone(), semantic.clone())
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": format!("Walked with Bea Soto, {c} was in the air."),
        "entities": [{"type": "Person", "name": format!("Bea {c}"), "summary": format!("A neighbour, {c}.")}]
    }))
    .unwrap();
    memory.remember(input, "logger").await.unwrap();
    Indexer::new(storage, semantic, version)
        .pass(&CancellationToken::new())
        .await
        .unwrap();
    let query = RecallInput {
        query: format!("who is Bea {c}"),
        focus: vec![],
        max_chars: None,
    };
    recall.recall(query).await.unwrap();

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("semantic index pass"), "{logs}");
    assert!(logs.contains("recall"), "{logs}");
    assert!(!logs.contains("zqcanary"), "{logs}");
    assert!(!logs.contains("Bea"), "{logs}");
}

const CANARY_SQL: [&str; 11] = [
    "UPDATE nodes SET canonical_name = canonical_name || ' ' || ?1 WHERE id = 2",
    "UPDATE nodes SET aliases = '[\"alias ' || ?1 || '\"]', summary = 'Sum ' || ?1 WHERE id = 1",
    "UPDATE edges SET note = 'Note ' || ?1 WHERE id = 1",
    "UPDATE documents SET text = text || ' ' || ?1 WHERE id IN (1, 5)",
    "UPDATE translation_originals SET text = text || ' ' || ?1",
    "UPDATE persona_sections SET content_markdown = content_markdown || ' ' || ?1",
    "UPDATE user_profile SET name = 'Name ' || ?1",
    "UPDATE conversations SET title = title || ' ' || ?1, content = content || ' ' || ?1, project = CASE WHEN project IS NULL THEN NULL ELSE 'proj ' || ?1 END",
    "UPDATE conversations SET external_id = 'ext-' || ?1 || id, session_id = CASE WHEN session_id IS NULL THEN NULL ELSE 'ext-' || ?1 || id END",
    "UPDATE node_attachment SET caption = 'Cap ' || ?1 WHERE trim(caption) <> ''",
    "UPDATE document_attachment SET caption = 'Cap ' || ?1",
];

#[tokio::test(flavor = "current_thread")]
async fn migration_logs_and_report_never_carry_user_content() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let src_dir = TempDir::new().unwrap();
    let src = agentk_fixture::build(src_dir.path()).await;
    let mut conn = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&src)
        .connect()
        .await
        .unwrap();
    for sql in CANARY_SQL {
        sqlx::query(sql).bind(&c).execute(&mut conn).await.unwrap();
    }
    sqlx::Connection::close(conn).await.unwrap();

    let planned = plan(read_agent_k(&src).await.unwrap(), &EnglishCheck::new()).unwrap();
    let dry = report_text(&planned.report);
    let dir = TempDir::new().unwrap();
    let storage = Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let dynamic: Arc<dyn Storage> = storage.clone();
    let memory = MemoryService::open(dynamic, Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let report = report_text(
        &memory
            .migrate_agent_k(planned, &BlobStore::beside(&dir.path().join("h.db")))
            .await
            .unwrap(),
    );

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("migrate agent-k"), "{logs}");
    let paths = [
        src.to_string_lossy().into_owned(),
        dir.path().to_string_lossy().into_owned(),
    ];
    for text in [&logs, &dry, &report] {
        for needle in [
            c.as_str(),
            "Lior",
            "Mara",
            "Sobremesa",
            "Fui a dar",
            "Calma",
            "Glaze notes",
            "zorblax",
            "pottery-site",
            "Raincoat on the hook",
            "Notes page",
            "invented",
        ] {
            assert!(!text.contains(needle), "{needle} leaked: {text}");
        }
        for (name, ..) in agentk_fixture::BLOBS {
            let sha = agentk_fixture::blob_sha(name);
            assert!(!text.contains(&sha), "sha256 of {name} leaked: {text}");
        }
        for external in agentk_fixture::CONV_EXTERNAL {
            assert!(!text.contains(external), "external id leaked: {text}");
        }
    }
    for field in [
        "conversations=3",
        "blobs=5",
        "attachments=4",
        "blob_bytes=171",
        "blob_files_written=5",
    ] {
        assert!(logs.contains(field), "{field} missing: {logs}");
    }
    for path in &paths {
        assert!(!logs.contains(path.as_str()) && !report.contains(path.as_str()));
    }
}

#[tokio::test(flavor = "current_thread")]
async fn forget_logs_never_carry_user_content() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("h.db");
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&path).await.unwrap());
    let svc = MemoryService::open(storage, Arc::new(SemanticService::off()))
        .await
        .unwrap()
        .with_blobs(BlobStore::beside(&path));
    let input: RememberInput = serde_json::from_value(json!({
        "text": format!("Met Pia Lund at the pier, {c} was in the air."),
        "entities": [{"type": "Person", "name": format!("Pia {c}")}]
    }))
    .unwrap();
    let out = svc.remember(input, "logger").await.unwrap();
    let handle = out.nodes[0].handle.clone();
    let request = |confirm| {
        serde_json::from_value::<ForgetRequest>(
            json!({"v": 1, "handle": handle, "with_documents": true, "confirm": confirm}),
        )
        .unwrap()
    };
    let ForgetResponse::Preview(p) = svc.forget(request(json!(null))).await.unwrap() else {
        panic!("expected preview");
    };
    svc.forget(request(json!(p.target_id))).await.unwrap();
    let read = ReadInput {
        handle: handle.clone(),
        offset: None,
    };
    assert!(svc.read(read).await.is_err());
    svc.purge_if_pending().await;

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("forget"), "{logs}");
    assert!(logs.contains("purge"), "{logs}");
    assert!(!logs.contains("zqcanary"), "{logs}");
    assert!(!logs.contains("Pia"), "{logs}");
    assert!(!logs.contains(&handle), "{logs}");
    assert!(!logs.contains(&handle[2..]), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
async fn capture_logs_carry_no_content() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let session = "7f1d2c3b-0a4e-4c5d-9e8f-112233445566";
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("h.db");
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&db).await.unwrap());
    let memory = Arc::new(
        MemoryService::open(storage, Arc::new(SemanticService::off()))
            .await
            .unwrap()
            .with_blobs(BlobStore::beside(&db)),
    );
    let spool = dir.path().join("capture");
    std::fs::create_dir_all(&spool).unwrap();
    let folder = dir.path().join(format!("path{c}"));
    std::fs::create_dir_all(&folder).unwrap();
    let transcript = folder.join(format!("{session}.jsonl"));
    std::fs::write(
        &transcript,
        format!(
            "{{\"type\":\"custom-title\",\"customTitle\":\"Title {c}\"}}\n\
             {{\"type\":\"user\",\"message\":{{\"content\":\"Text {c}\"}}}}\n"
        ),
    )
    .unwrap();
    let entry = CaptureSpool {
        v: CAPTURE_V,
        session_id: session.into(),
        transcript_path: transcript.clone(),
        project: Some(format!("project{c}")),
        queued_at_ms: 1,
    };
    std::fs::write(
        spool.join(format!("{session}.json")),
        serde_json::to_vec(&entry).unwrap(),
    )
    .unwrap();
    std::fs::write(spool.join("junk.json"), b"{}").unwrap();
    let capture = CaptureService::new(memory.clone(), spool);
    assert_eq!(capture.drain().await.captured, 1);

    let request = |confirm| ForgetConversationRequest {
        v: 1,
        session: session.into(),
        confirm,
    };
    let ForgetConversationResponse::Preview(p) =
        memory.forget_conversation(request(None)).await.unwrap()
    else {
        panic!("expected preview");
    };
    memory
        .forget_conversation(request(Some(p.target_id)))
        .await
        .unwrap();

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("captured") && logs.contains("dropped"),
        "{logs}"
    );
    assert!(logs.contains("conversation"), "{logs}");
    for leaked in ["zqcanary", session, dir.path().to_str().unwrap(), "Pia"] {
        assert!(!logs.contains(leaked), "{leaked} leaked: {logs}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn library_logs_counts_only() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": format!("Invented afternoon note, {c} was there."),
        "entities": [{"type": "Person", "name": format!("Alder {c}"), "summary": format!("About {c}.")}]
    }))
    .unwrap();
    memory.remember(input, "invented-cli").await.unwrap();
    let conversation = Uuid::now_v7();
    let mut tx = storage.begin_write().await.unwrap();
    tx.insert_conversation(&NewConversation {
        id: conversation,
        client: "invented-cc".into(),
        external_id: "session-1".into(),
        title: format!("Title {c}"),
        text: format!("### \u{1F9D1} User\n\nText {c}\n"),
        project: None,
        started_at: Some(5),
        ended_at: None,
        msg_count: Some(1),
        raw_sha256: None,
        at_ms: 5,
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let library = LibraryService::new(storage);
    let key = PageKey {
        ms: 0,
        id: Uuid::nil(),
        text: Some("a".into()),
    };
    let nodes = library
        .nodes(
            NodeListFilter::default(),
            NodeSort::Name,
            PageAt::After(key),
        )
        .await
        .unwrap();
    assert_eq!(nodes.items.len(), 1);
    let cursor = nodes.prev.expect("prev cursor");
    assert!(
        cursor.contains(&c.to_lowercase()),
        "cursor must carry the name: {cursor}"
    );
    library
        .documents(DocListFilter::default(), DateSort::Newest, PageAt::First)
        .await
        .unwrap();
    library.conversations(PageAt::First).await.unwrap();
    assert!(library.conversation(conversation).await.unwrap().is_some());

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("library"), "{logs}");
    assert!(logs.contains("rows=") && logs.contains("list="), "{logs}");
    for leaked in ["zqcanary", "Alder", "alder", "Title", "Text", "afternoon"] {
        assert!(!logs.contains(leaked), "{leaked} leaked: {logs}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn graph_logs_counts_only() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": format!("Invented harbor note, {c} was there."),
        "entities": [
            {"type": "Person", "name": format!("Alder {c}")},
            {"type": "Person", "name": "Bea"}
        ],
        "links": [{"from": format!("Alder {c}"), "type": "friend_of", "to": "Bea"}]
    }))
    .unwrap();
    let out = memory.remember(input, "invented-cli").await.unwrap();
    let handles: Vec<String> = out.nodes.iter().map(|n| n.handle.clone()).collect();
    buf.0.lock().unwrap().clear();

    let graph = LibraryService::new(storage).graph().await.unwrap();
    assert_eq!(graph.nodes.len(), 2);

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("list=\"graph\"") || logs.contains("list=graph "),
        "{logs}"
    );
    assert!(logs.contains("rows=2"), "{logs}");
    let mut leaks = vec!["zqcanary", "Alder", "alder", "Bea", "harbor", "friend_of"];
    leaks.extend(handles.iter().map(String::as_str));
    for leaked in leaks {
        assert!(!logs.contains(leaked), "{leaked} leaked: {logs}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn detail_logs_counts_only() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": format!("Invented afternoon note, {c} was there."),
        "entities": [
            {"type": "Person", "name": format!("Alder {c}"), "aliases": [format!("Elder {c}")],
             "summary": format!("About {c}.")},
            {"type": "Person", "name": "Bea"}
        ],
        "links": [{"from": format!("Alder {c}"), "type": "related_to", "to": "Bea",
                   "note": format!("Note {c}")}]
    }))
    .unwrap();
    let out = memory.remember(input, "invented-cli").await.unwrap();
    let (node, doc) = (out.nodes[0].handle.clone(), out.document.unwrap().handle);

    let library = LibraryService::new(storage);
    let detail = library.node(&node).await.unwrap();
    assert_eq!(detail.links.len(), 1);
    library
        .node_documents(
            &node,
            DocListFilter::default(),
            DateSort::Newest,
            PageAt::First,
        )
        .await
        .unwrap();
    let history = library.node_history(&node, None).await.unwrap();
    assert!(!history.items.is_empty());
    library.document(&doc).await.unwrap();

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    for list in ["node", "node_documents", "node_history", "document"] {
        assert!(
            logs.contains(&format!("list=\"{list}\"")) || logs.contains(&format!("list={list} ")),
            "{list} missing: {logs}"
        );
    }
    assert!(logs.contains("rows="), "{logs}");
    let leaks = [
        "zqcanary",
        "Alder",
        "alder",
        "Elder",
        "Bea",
        "Note",
        "afternoon",
        "About",
        node.as_str(),
        doc.as_str(),
    ];
    for leaked in leaks {
        assert!(!logs.contains(leaked), "{leaked} leaked: {logs}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn relation_logs_counts_only() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": format!("Invented harbor note, {c} was there."),
        "entities": [
            {"type": "Person", "name": format!("Alder {c}")},
            {"type": "Person", "name": "Bea"}
        ],
        "links": [{"from": format!("Alder {c}"), "type": "friend_of", "to": "Bea",
                   "note": format!("Note {c}")}]
    }))
    .unwrap();
    let out = memory.remember(input, "invented-cli").await.unwrap();
    let mut handles: Vec<String> = out.nodes.iter().map(|n| n.handle.clone()).collect();
    let keys: Vec<&str> = out.nodes.iter().map(|n| &n.handle[2..]).collect();
    buf.0.lock().unwrap().clear();

    let found = LibraryService::new(storage)
        .relation(keys[0], "friend_of", keys[1])
        .await
        .unwrap();
    assert!(matches!(found.source, RelationSource::Recorded(_)));

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("list=\"relation\"") || logs.contains("list=relation "),
        "{logs}"
    );
    assert!(logs.contains("rows=1"), "{logs}");
    handles.push(out.document.unwrap().handle);
    let mut leaks = vec![
        "zqcanary",
        "Alder",
        "alder",
        "Bea",
        "harbor",
        "friend_of",
        "Note",
    ];
    leaks.extend(handles.iter().map(|h| &h[2..]));
    for leaked in leaks {
        assert!(!logs.contains(leaked), "{leaked} leaked: {logs}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn activity_logs_counts_only() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": format!("Invented harbor note, {c} was there."),
        "entities": [
            {"type": "Person", "name": format!("Alder {c}"), "aliases": [format!("Elder {c}")],
             "summary": format!("About {c}.")},
            {"type": "Person", "name": "Bea"}
        ],
        "links": [{"from": format!("Alder {c}"), "type": "related_to", "to": "Bea"}]
    }))
    .unwrap();
    let out = memory.remember(input, "invented-cli").await.unwrap();
    let handles: Vec<String> = out.nodes.iter().map(|n| n.handle.clone()).collect();

    let params: ActivityParams = serde_json::from_value(json!({"client": "invented-cli"})).unwrap();
    let library = LibraryService::new(storage);
    let page = library.activity(params.check().unwrap()).await.unwrap();
    assert!(!page.items.is_empty());
    library.activity_facets().await.unwrap();

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("list=\"activity\"") || logs.contains("list=activity "),
        "{logs}"
    );
    assert!(logs.contains("rows="), "{logs}");
    let mut leaks = vec![
        "zqcanary", "Alder", "alder", "Elder", "Bea", "harbor", "About",
    ];
    leaks.extend(handles.iter().map(String::as_str));
    for leaked in leaks {
        assert!(!logs.contains(leaked), "{leaked} leaked: {logs}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn password_change_logs_no_secret() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    const NEW: &str = "alder-harbor-bea-0002";
    let dir = TempDir::new().unwrap();
    let cloud = common::spawn_cloud(dir.path()).await;
    let cookie = common::web::login(&cloud).await;
    let _other = common::web::login(&cloud).await;
    let origin = common::web::same_origin(cloud.addr);
    let body = json!({"current": cloud.password, "new": NEW}).to_string();
    let reply = common::web::web_request(
        cloud.addr,
        "POST",
        "/api/settings/password",
        Some(&cookie),
        Some(&origin),
        Some(common::web::JSON),
        Some(&body),
    )
    .await;
    assert_eq!(reply.status, 204);

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("sessions_revoked=1"), "{logs}");
    assert!(logs.contains("admin password changed"), "{logs}");
    for secret in [cloud.password.as_str(), NEW, "alderharborbea0002", "hps_"] {
        assert!(!logs.contains(secret), "{secret} leaked: {logs}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn local_routes_log_no_content() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "invented-cli").await;
    call(
        &client,
        "remember",
        json!({
            "text": format!("Invented note about {c} flying."),
            "entities": [{"type": "Theme", "name": format!("Theme {c}")}]
        }),
    )
    .await;
    let addr = svc.addr;
    let get = |path: String| async move { common::http(addr, &path, None, None, None).await };
    assert_eq!(get(format!("/v1/search?q={c}")).await.status, 200);
    assert_eq!(get("/v1/library/nodes".to_owned()).await.status, 200);
    assert_eq!(get("/v1/library/documents".to_owned()).await.status, 200);
    let read = get(format!("/v1/read?handle=n:{c}")).await;
    assert!(read.status >= 400);
    let put = common::http_bytes(
        svc.addr,
        "PUT",
        "/v1/config",
        None,
        None,
        Some(
            json!({"v": 1, "key": "timezone", "value": c})
                .to_string()
                .into_bytes(),
        ),
    )
    .await;
    assert_eq!(put.status, 422);

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(!logs.contains("zqcanary"), "{logs}");
    for leaked in ["Invented note", "flying"] {
        assert!(!logs.contains(leaked), "{leaked} leaked: {logs}");
    }
}

#[tokio::test]
async fn loser_logs_carry_no_content() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let set = |n: u128, device: &str, ms: u64, content: String| {
        use hippocampus::domain::change::{PAYLOAD_V, PersonaSet};
        use hippocampus::domain::{Change, ChangeRecord, Hlc, PersonaSection, persona_id};
        let payload = PersonaSet {
            v: PAYLOAD_V,
            section: PersonaSection::Profile,
            content,
            client: "cli".into(),
            base_rev: Hlc::ZERO.encode(),
        };
        ChangeRecord {
            change_id: uuid::Uuid::from_u128(n),
            device_id: device.into(),
            hlc: Hlc { ms, counter: 0 },
            change: Change::PersonaSet(persona_id(PersonaSection::Profile), payload),
        }
    };
    memory
        .apply(&[set(1, "dev-b", 2_000, format!("Invented winner {c}."))])
        .await
        .unwrap();
    memory
        .apply(&[set(2, "dev-a", 1_000, format!("Invented loser {c}."))])
        .await
        .unwrap();
    drop(memory);
    storage.close().await;
    drop(storage);
    let svc = spawn_service(dir.path()).await;
    let view = common::http(svc.addr, "/v1/persona/losers", None, None, None).await;
    assert_eq!(view.status, 200);
    assert!(view.body.contains(&c));
    let body =
        json!({"v": 1, "section": "profile", "rev": "0000000001000.00000", "device": "dev-a"});
    let reply = common::http_bytes(
        svc.addr,
        "POST",
        "/v1/persona/losers/dismiss",
        None,
        None,
        Some(body.to_string().into_bytes()),
    )
    .await;
    assert_eq!(reply.status, 200);

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(!logs.contains("zqcanary"), "{logs}");
    assert!(!logs.contains("Invented"), "{logs}");
    assert!(!logs.contains("dev-a"), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
async fn suggest_logs_counts_never_the_query() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .with_max_level(Level::TRACE)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": "An invented note.",
        "entities": [{"type": "Person", "name": format!("Bea {c}"), "aliases": [format!("alias {c}")]}]
    }))
    .unwrap();
    memory.remember(input, "invented-cli").await.unwrap();
    let found = LibraryService::new(storage).suggest(&c).await.unwrap();
    assert_eq!(found.pages.len(), 1);

    let cloud_dir = TempDir::new().unwrap();
    let cloud = common::spawn_cloud(cloud_dir.path()).await;
    let rejected = common::web::get(cloud.addr, &format!("/api/suggest?q={c}"), None).await;
    assert_eq!(rejected.status, 401);

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("suggest"), "{logs}");
    assert!(logs.contains("rows=1"), "{logs}");
    assert!(logs.contains("request rejected"), "{logs}");
    assert!(!logs.contains("zqcanary"), "{logs}");
    assert!(!logs.contains("Bea"), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
async fn web_search_paths_never_log_the_query() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .with_max_level(Level::TRACE)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let cloud = common::spawn_cloud(dir.path()).await;
    let cookie = common::web::login(&cloud).await;
    let cases = [
        (format!("q={c}"), Some(cookie.as_str()), 200),
        (format!("q={c}&type={c}"), Some(cookie.as_str()), 400),
        (format!("q={c}&{c}=1"), Some(cookie.as_str()), 400),
        (format!("q={c}"), None, 401),
    ];
    for (qs, session, status) in cases {
        let path = format!("/api/search?{qs}");
        let reply = common::web::get(cloud.addr, &path, session).await;
        assert_eq!(reply.status, status, "{qs}");
    }
    let page = common::web::get(cloud.addr, &format!("/search?q={c}"), None).await;
    // Without a built web UI the route answers 503 before the session check.
    if page.status != 503 {
        assert_eq!(page.status, 303);
        assert!(page.header("location").is_some_and(|l| l.contains(&c)));
    }

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("filters=0"), "{logs}");
    assert!(logs.contains("request rejected"), "{logs}");
    assert!(!logs.contains("zqcanary"), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
async fn persona_read_logs_nothing() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .with_max_level(Level::TRACE)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let mut tx = storage.begin_write().await.unwrap();
    tx.put_persona(&hippocampus::storage::PersonaRow {
        section: hippocampus::domain::PersonaSection::Identity,
        content: format!("Invented {c}"),
        updated_by: format!("client-{c}"),
        rev: hippocampus::domain::Hlc { ms: 1, counter: 0 },
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();
    buf.0.lock().unwrap().clear();

    let found = LibraryService::new(storage).persona().await.unwrap();
    assert!(found.sections[1].content.is_some());

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.is_empty(), "{logs}");
}

#[tokio::test(flavor = "current_thread")]
async fn dictionary_logs_counts_never_the_query() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .with_max_level(Level::TRACE)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": "An invented note.",
        "entities": [{"type": "Term", "name": format!("Bea {c}"), "aliases": [format!("alias {c}")]}]
    }))
    .unwrap();
    memory.remember(input, "invented-cli").await.unwrap();
    buf.0.lock().unwrap().clear();

    let key = PageKey {
        ms: 0,
        id: Uuid::nil(),
        text: Some("aardvark".into()),
    };
    let found = LibraryService::new(storage)
        .dictionary(Some(&c), PageAt::After(key))
        .await
        .unwrap();
    assert_eq!(found.items.len(), 1);

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("list=\"dictionary\"") || logs.contains("list=dictionary "),
        "{logs}"
    );
    assert!(logs.contains("rows=1"), "{logs}");
    for leaked in ["zqcanary", "Bea", "alias ", "aardvark"] {
        assert!(!logs.contains(leaked), "{leaked} leaked: {logs}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn timeline_logs_counts_only() {
    let buf = Buf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .with_max_level(Level::TRACE)
        .finish()
        .with(log_filter(Level::TRACE));
    let _guard = tracing::subscriber::set_default(subscriber);

    let c = canary();
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": format!("Invented note {c}."), "occurred_at": "1987-06-05",
        "entities": [{"type": "Person", "name": format!("Bea {c}")}]
    }))
    .unwrap();
    let out = memory.remember(input, "invented-cli").await.unwrap();
    let node = out.nodes[0].handle.clone();
    buf.0.lock().unwrap().clear();

    let library = LibraryService::new(storage);
    let scope = std::slice::from_ref(&node);
    library.timeline_periods(Some("1987"), scope).await.unwrap();
    let key = PageKey {
        ms: i64::MAX,
        id: Uuid::nil(),
        text: Some("1987-06-09".into()),
    };
    let found = library
        .timeline_memories("1987-06", scope, PageAt::After(key))
        .await
        .unwrap();
    assert_eq!(found.items.len(), 1);
    library.timeline_choices(Some(node.clone())).await.unwrap();

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    for list in ["timeline_periods", "timeline_memories", "timeline_choices"] {
        assert!(logs.contains(list), "{list}: {logs}");
    }
    let node_key = node.split_once(':').unwrap().1;
    for leaked in ["zqcanary", "Bea", node_key, "1987"] {
        assert!(!logs.contains(leaked), "{leaked} leaked: {logs}");
    }
}
