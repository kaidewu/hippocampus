use std::sync::Arc;

use hippocampus::domain::{ErrorCode, Hlc, NodeType};
use hippocampus::mcp::render;
use hippocampus::schemas::{
    DocOutcome, DocStatus, FieldError, NodeOutcome, NodeStatus, ReadInput, ReadOutput,
    RememberInput, RememberOutcome, ToolError,
};
use hippocampus::services::{MemoryService, SemanticService, ServiceError};
use hippocampus::storage::Storage;
use hippocampus::storage::sqlite::SqliteStorage;
use serde_json::{Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use uuid::Uuid;

struct Fixture {
    svc: MemoryService,
    pool: SqlitePool,
    _dir: TempDir,
}

async fn fixture() -> Fixture {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("data").join("h.db");
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&path).await.unwrap());
    let svc = MemoryService::open(storage, Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    Fixture {
        svc,
        pool,
        _dir: dir,
    }
}

fn inp(v: Value) -> RememberInput {
    serde_json::from_value(v).unwrap()
}

async fn count(pool: &SqlitePool, table: &str) -> i64 {
    let sql: &'static str = match table {
        "nodes" => "SELECT count(*) FROM nodes",
        "documents" => "SELECT count(*) FROM documents",
        "edges" => "SELECT count(*) FROM edges",
        "changes" => "SELECT count(*) FROM changes",
        "node_documents" => "SELECT count(*) FROM node_documents",
        _ => unreachable!(),
    };
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

async fn changes(pool: &SqlitePool) -> Vec<(String, String, String)> {
    sqlx::query_as("SELECT entity, op, payload FROM changes ORDER BY seq")
        .fetch_all(pool)
        .await
        .unwrap()
}

fn ops(rows: &[(String, String, String)], entity: &str, op: &str) -> usize {
    rows.iter().filter(|r| r.0 == entity && r.1 == op).count()
}

async fn ok(f: &Fixture, v: Value) -> RememberOutcome {
    f.svc.remember(inp(v), "claude-code").await.unwrap()
}

async fn read(f: &Fixture, handle: &str, offset: Option<u32>) -> Result<ReadOutput, ServiceError> {
    f.svc
        .read(ReadInput {
            handle: handle.to_owned(),
            offset,
        })
        .await
}

const TEXT: &str = "Met Ana Ruiz today and felt some anxiety about the week ahead.";

fn two_entities() -> Value {
    json!({
        "text": TEXT,
        "entities": [
            {"type": "Person", "name": "Ana Ruiz", "summary": "Close friend."},
            {"type": "Theme", "name": "Anxiety"}
        ],
        "links": [{"from": "Ana Ruiz", "type": "related_to", "to": "Anxiety", "note": "came up"}]
    })
}

#[tokio::test]
async fn atomic_write_creates_rows_changes_and_ids() {
    let f = fixture().await;
    let out = ok(&f, two_entities()).await;
    assert_eq!(out.document.as_ref().unwrap().status, DocStatus::New);
    assert_eq!(out.nodes.len(), 2);
    assert_eq!(out.links_new, 1);
    assert_eq!(count(&f.pool, "documents").await, 1);
    assert_eq!(count(&f.pool, "nodes").await, 2);
    assert_eq!(count(&f.pool, "node_documents").await, 2);
    assert_eq!(count(&f.pool, "edges").await, 1);
    let rows = changes(&f.pool).await;
    assert_eq!(rows.len(), 6);
    assert_eq!(ops(&rows, "document", "create"), 1);
    assert_eq!(ops(&rows, "node", "create"), 2);
    assert_eq!(ops(&rows, "node_document", "add"), 2);
    assert_eq!(ops(&rows, "edge", "create"), 1);
    let doc: Uuid = sqlx::query_scalar("SELECT id FROM documents")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let edge: Uuid = sqlx::query_scalar("SELECT id FROM edges")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(doc.get_version_num(), 5);
    assert_eq!(edge.get_version_num(), 5);
    let nodes: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM nodes")
        .fetch_all(&f.pool)
        .await
        .unwrap();
    let change_ids: Vec<Uuid> = sqlx::query_scalar("SELECT change_id FROM changes")
        .fetch_all(&f.pool)
        .await
        .unwrap();
    assert!(
        nodes
            .iter()
            .chain(&change_ids)
            .all(|i| i.get_version_num() == 7)
    );
    let hlcs: Vec<String> = sqlx::query_scalar("SELECT hlc FROM changes ORDER BY seq")
        .fetch_all(&f.pool)
        .await
        .unwrap();
    let parsed: Vec<Hlc> = hlcs.iter().map(|h| Hlc::parse(h).unwrap()).collect();
    assert!(parsed.windows(2).all(|w| w[0] < w[1]));
}

#[tokio::test]
async fn client_stamp_is_stored_on_document_and_payload() {
    let f = fixture().await;
    f.svc
        .remember(inp(json!({"text": TEXT})), "claude-code")
        .await
        .unwrap();
    let client: String = sqlx::query_scalar("SELECT client FROM documents")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(client, "claude-code");
    let rows = changes(&f.pool).await;
    let payload: Value = serde_json::from_str(&rows[0].2).unwrap();
    assert_eq!(payload["client"], "claude-code");
    assert_eq!(payload["author"], "agent");
    assert_eq!(payload["kind"], "reflection");
}

#[tokio::test]
async fn resolution_by_fold_name_alias_and_ref() {
    let f = fixture().await;
    let first = ok(
        &f,
        json!({"entities": [{"type": "Person", "name": "Ana Ruiz", "aliases": ["Ani"]}]}),
    )
    .await;
    let handle = first.nodes[0].handle.clone();
    let by_fold = ok(
        &f,
        json!({"entities": [{"type": "Person", "name": "ANA  ruíz"}]}),
    )
    .await;
    assert_eq!(by_fold.nodes[0].handle, handle);
    assert_eq!(by_fold.nodes[0].status, NodeStatus::Unchanged);
    let by_alias = ok(&f, json!({"entities": [{"type": "Person", "name": "Ani"}]})).await;
    assert_eq!(by_alias.nodes[0].handle, handle);
    let by_ref = ok(&f, json!({"entities": [{"type": "Person", "ref": handle}]})).await;
    assert_eq!(by_ref.nodes[0].handle, handle);
    assert_eq!(by_ref.nodes[0].name, "Ana Ruiz");
    assert_eq!(count(&f.pool, "nodes").await, 1);
}

#[tokio::test]
async fn same_name_other_type_creates_new_node() {
    let f = fixture().await;
    ok(
        &f,
        json!({"entities": [{"type": "Person", "name": "Ana Ruiz"}]}),
    )
    .await;
    let other = ok(
        &f,
        json!({"entities": [{"type": "Brand", "name": "Ana Ruiz"}]}),
    )
    .await;
    assert_eq!(other.nodes[0].status, NodeStatus::New);
    assert_eq!(count(&f.pool, "nodes").await, 2);
}

#[tokio::test]
async fn self_entity_is_a_singleton() {
    let f = fixture().await;
    let a = ok(&f, json!({"entities": [{"type": "Self", "name": "Me"}]})).await;
    let b = ok(
        &f,
        json!({"entities": [{"type": "Self", "name": "Someone Else"}]}),
    )
    .await;
    assert_eq!(a.nodes[0].handle, b.nodes[0].handle);
    assert_eq!(b.nodes[0].status, NodeStatus::Unchanged);
    assert_eq!(count(&f.pool, "nodes").await, 1);
    let twice = rejected(
        &f,
        json!({"entities": [{"type": "Self", "name": "A"}, {"type": "Self", "name": "B"}]}),
    )
    .await;
    assert_eq!(twice[0].1, ErrorCode::DuplicateEntity);
}

#[tokio::test]
async fn concurrent_remember_with_same_new_name_creates_one_node() {
    let f = fixture().await;
    let call = |text: &'static str| {
        f.svc.remember(
            inp(json!({"text": text, "entities": [{"type": "Person", "name": "Zed Example"}]})),
            "claude-code",
        )
    };
    let (a, b) = tokio::join!(
        call("First note about Zed Example here."),
        call("Second note about Zed Example here.")
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.nodes[0].handle, b.nodes[0].handle);
    assert_eq!(count(&f.pool, "nodes").await, 1);
    assert_eq!(count(&f.pool, "documents").await, 2);
}

#[tokio::test]
async fn identical_text_returns_existing_document_handle() {
    let f = fixture().await;
    let first = ok(&f, json!({"text": TEXT})).await;
    let before = changes(&f.pool).await.len();
    let again = ok(&f, json!({"text": format!("{TEXT}\r\n")})).await;
    let doc = again.document.unwrap();
    assert_eq!(doc.status, DocStatus::Duplicate);
    assert_eq!(doc.handle, first.document.unwrap().handle);
    assert_eq!(count(&f.pool, "documents").await, 1);
    assert_eq!(changes(&f.pool).await.len(), before);
}

#[tokio::test]
async fn identical_full_call_twice_adds_no_changes() {
    let f = fixture().await;
    ok(&f, two_entities()).await;
    let before = changes(&f.pool).await.len();
    let again = ok(&f, two_entities()).await;
    assert_eq!(changes(&f.pool).await.len(), before);
    assert_eq!(again.links_unchanged, 1);
    assert_eq!(again.links_new + again.links_updated, 0);
    assert!(
        again
            .nodes
            .iter()
            .all(|n| n.status == NodeStatus::Unchanged)
    );
}

#[tokio::test]
async fn updates_append_one_change_each() {
    let f = fixture().await;
    ok(&f, two_entities()).await;
    let same = ok(
        &f,
        json!({"entities": [{"type": "Person", "name": "Ana Ruiz", "summary": "Close friend."}]}),
    )
    .await;
    assert_eq!(same.nodes[0].status, NodeStatus::Unchanged);
    assert_eq!(ops(&changes(&f.pool).await, "node", "update"), 0);
    let new_summary = ok(
        &f,
        json!({"entities": [{"type": "Person", "name": "Ana Ruiz", "summary": "Old friend."}]}),
    )
    .await;
    assert_eq!(new_summary.nodes[0].status, NodeStatus::Updated);
    let alias = ok(&f, json!({"entities": [{"type": "Person", "name": "Ana Ruiz", "aliases": ["Ani", "ana  ruiz"]}]})).await;
    assert_eq!(alias.nodes[0].status, NodeStatus::Updated);
    let note = ok(&f, json!({"entities": [{"type": "Person", "name": "Ana Ruiz"}, {"type": "Theme", "name": "Anxiety"}], "links": [{"from": "Ana Ruiz", "type": "related_to", "to": "Anxiety", "note": "came back"}]})).await;
    assert_eq!(note.links_updated, 1);
    let rows = changes(&f.pool).await;
    assert_eq!(ops(&rows, "node", "update"), 1);
    assert_eq!(ops(&rows, "node", "add_alias"), 1);
    assert_eq!(ops(&rows, "edge", "update"), 1);
    let update = rows
        .iter()
        .find(|r| r.0 == "node" && r.1 == "update")
        .unwrap();
    let payload: Value = serde_json::from_str(&update.2).unwrap();
    assert_eq!(payload["set"]["summary"], "Old friend.");
    assert_eq!(count(&f.pool, "edges").await, 1);
}

async fn rejected(f: &Fixture, v: Value) -> Vec<(String, ErrorCode)> {
    match f.svc.remember(inp(v), "claude-code").await {
        Err(ServiceError::Invalid(issues)) => {
            issues.into_iter().map(|i| (i.path, i.code)).collect()
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
}

async fn seed_handles(f: &Fixture) {
    for (id, handle, name) in [
        (Uuid::now_v7(), "abcdef0000000000", "Ana Ruiz"),
        (Uuid::now_v7(), "abcdef1111111111", "Anxiety"),
    ] {
        sqlx::query(
            "INSERT INTO nodes (id, handle, type, name, name_norm, created_at, updated_at) \
             VALUES (?1, ?2, 'Person', ?3, ?3, 0, 0)",
        )
        .bind(id)
        .bind(handle)
        .bind(name)
        .execute(&f.pool)
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn validation_codes_and_nothing_written() {
    let f = fixture().await;
    let ana = ok(
        &f,
        json!({"entities": [{"type": "Person", "name": "Ana Ruiz"}]}),
    )
    .await;
    seed_handles(&f).await;
    let baseline = count(&f.pool, "changes").await;
    let cases: Vec<(Value, &str, ErrorCode)> = vec![
        (
            json!({"entities": [{"type": "Persn", "name": "X Y"}]}),
            "entities[0].type",
            ErrorCode::UnknownType,
        ),
        (
            json!({"entities": [{"type": "Theme", "name": "Anxiety", "summary": "word ".repeat(401)}]}),
            "entities[0].summary",
            ErrorCode::TooLong,
        ),
        (
            json!({"text": TEXT, "kind": "analysis"}),
            "kind",
            ErrorCode::KindNotAllowed,
        ),
        (
            json!({"entities": [{"type": "Person", "ref": "n:zzzzzz"}]}),
            "entities[0]",
            ErrorCode::UnknownHandle,
        ),
        (
            json!({"entities": [{"type": "Person", "ref": "n:abcdef"}]}),
            "entities[0]",
            ErrorCode::AmbiguousHandle,
        ),
        (
            json!({"entities": [{"type": "Place", "ref": ana.nodes[0].handle}]}),
            "entities[0]",
            ErrorCode::TypeMismatch,
        ),
        (
            json!({"entities": [{"type": "Person", "name": "Bea Soto"}], "links": [{"from": "Bea Soto", "type": "friend_of", "to": "Nobody Here"}]}),
            "links[0].to",
            ErrorCode::UnresolvedLink,
        ),
        (
            json!({"entities": [{"type": "Person", "name": "Bea Soto"}], "links": [{"from": "Bea Soto", "type": "friend_of", "to": "bea soto"}]}),
            "links[0].to",
            ErrorCode::SelfLink,
        ),
        (
            json!({"entities": [{"type": "Person", "name": "Bea Soto"}, {"type": "Person", "name": "BEA  soto"}]}),
            "entities[1]",
            ErrorCode::DuplicateEntity,
        ),
        (
            json!({"kind": "journal"}),
            "kind",
            ErrorCode::FieldWithoutText,
        ),
        (json!({}), "text", ErrorCode::EmptyWrite),
        (
            json!({"text": TEXT, "occurred_at": "2026-02-30"}),
            "occurred_at",
            ErrorCode::InvalidDate,
        ),
    ];
    for (input, path, code) in cases {
        let issues = rejected(&f, input).await;
        assert!(
            issues.contains(&(path.to_owned(), code)),
            "{code:?} not in {issues:?}"
        );
        assert_eq!(count(&f.pool, "changes").await, baseline);
    }
}

#[tokio::test]
async fn agent_cannot_write_analysis_even_with_entities() {
    let f = fixture().await;
    let issues = rejected(
        &f,
        json!({"text": TEXT, "kind": "analysis", "entities": [{"type": "Person", "name": "Ana Ruiz"}]}),
    )
    .await;
    assert_eq!(issues.len(), 1);
    assert_eq!(count(&f.pool, "nodes").await, 0);
    assert_eq!(count(&f.pool, "documents").await, 0);
}

#[tokio::test]
async fn multi_error_input_reports_every_issue() {
    let f = fixture().await;
    let issues = rejected(
        &f,
        json!({
            "text": TEXT, "kind": "analysis", "occurred_at": "1899",
            "entities": [
                {"type": "Persn", "name": "A B"},
                {"type": "Theme", "name": "Anxiety", "summary": "word ".repeat(401)}
            ],
            "links": [{"from": "A B", "type": "Bad", "to": "Anxiety"}]
        }),
    )
    .await;
    let found: Vec<&str> = issues.iter().map(|i| i.0.as_str()).collect();
    for path in [
        "kind",
        "occurred_at",
        "entities[0].type",
        "entities[1].summary",
        "links[0].type",
    ] {
        assert!(found.contains(&path), "{path} missing in {found:?}");
    }
    assert_eq!(count(&f.pool, "changes").await, 0);
}

#[tokio::test]
async fn failing_edge_insert_rolls_everything_back() {
    let f = fixture().await;
    sqlx::query(
        "CREATE TRIGGER boom BEFORE INSERT ON edges BEGIN SELECT RAISE(ABORT,'boom'); END;",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    let err = f
        .svc
        .remember(inp(two_entities()), "claude-code")
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::Storage(_)));
    assert!(matches!(err.to_tool_error(), ToolError::Internal { .. }));
    for table in ["nodes", "documents", "node_documents", "edges", "changes"] {
        assert_eq!(count(&f.pool, table).await, 0, "{table}");
    }
}

fn node(o: ReadOutput) -> hippocampus::schemas::NodeCard {
    match o {
        ReadOutput::Node(c) => c,
        other => panic!("expected node, got {other:?}"),
    }
}

fn page(o: ReadOutput) -> hippocampus::schemas::DocumentPage {
    match o {
        ReadOutput::Document(p) => p,
        other => panic!("expected document, got {other:?}"),
    }
}

async fn read_err(f: &Fixture, handle: &str, offset: Option<u32>) -> String {
    match read(f, handle, offset).await {
        Err(e) => render::error_block(&e.to_tool_error()),
        Ok(o) => panic!("expected error, got {o:?}"),
    }
}

#[tokio::test]
async fn node_card_exact_text() {
    let f = fixture().await;
    let first = ok(
        &f,
        json!({
            "text": "First line of the document\nsecond line", "occurred_at": "2026-09-14",
            "entities": [
                {"type": "Person", "name": "Ana Ruiz", "aliases": ["Anita", "Ani"],
                 "summary": "Close friend since university, works as a nurse."},
                {"type": "Person", "name": "Bea Soto"}
            ],
            "links": [{"from": "Ana Ruiz", "type": "friend_of", "to": "Bea Soto", "note": "met in first year"}]
        }),
    )
    .await;
    let second = ok(
        &f,
        json!({
            "entities": [{"type": "Person", "name": "Carla Ruiz"}, {"type": "Person", "name": "Ana Ruiz"}],
            "links": [{"from": "Carla Ruiz", "type": "sister_of", "to": "Ana Ruiz"}]
        }),
    )
    .await;
    let (ana, bea) = (&first.nodes[0].handle, &first.nodes[1].handle);
    let carla = &second.nodes[0].handle;
    let doc = &first.document.as_ref().unwrap().handle;
    let card = node(read(&f, ana, Some(99)).await.unwrap());
    let expected = format!(
        "{ana} Ana Ruiz [Person]\naka: Ani, Anita\nsummary: Close friend since university, works as a nurse.\nlinks (2):\n-friend_of-> {bea} Bea Soto [Person]: met in first year\n<-sister_of- {carla} Carla Ruiz [Person]\ndocs (1):\n{doc} 2026-09-14 reflection: First line of the document"
    );
    assert_eq!(render::node_card(&card, 0).unwrap(), expected);
}

#[tokio::test]
async fn document_pages_by_char_offset() {
    let f = fixture().await;
    let text = format!("{}abcdefgh!", "abcdefgh ".repeat(4999));
    assert_eq!(text.chars().count(), 45_000);
    let out = ok(
        &f,
        json!({"text": text, "lang": "en", "entities": [{"type": "Person", "name": "Ana Ruiz"}]}),
    )
    .await;
    let handle = out.document.unwrap().handle;
    let p1 = page(read(&f, &handle, None).await.unwrap());
    assert_eq!(
        (p1.start, p1.end, p1.total, p1.next_offset),
        (0, 20_000, 45_000, Some(20_000))
    );
    assert_eq!(p1.nodes.len(), 1);
    assert!(render::document_page(&p1).contains("chars 0-20000/45000 · next_offset 20000\n"));
    let p2 = page(read(&f, &handle, Some(20_000)).await.unwrap());
    assert_eq!(
        (p2.start, p2.end, p2.next_offset),
        (20_000, 40_000, Some(40_000))
    );
    let p3 = page(read(&f, &handle, Some(40_000)).await.unwrap());
    assert_eq!((p3.start, p3.end, p3.next_offset), (40_000, 45_000, None));
    let shown = render::document_page(&p3);
    assert!(shown.contains("chars 40000-45000/45000 · end\n"));
    assert!(shown.starts_with(&format!("{handle} ")));
    assert!(shown.contains("lang en · author agent · client claude-code"));
    let joined = format!("{}{}{}", p1.text, p2.text, p3.text);
    assert_eq!(joined, text);
    let err = read_err(&f, &handle, Some(45_000)).await;
    assert!(err.contains("- offset: offset_out_of_range:"), "{err}");
}

#[tokio::test]
async fn offsets_count_chars_not_bytes() {
    let f = fixture().await;
    let text = "é😀".repeat(10_005);
    let out = ok(&f, json!({"text": text, "lang": "und"})).await;
    let handle = out.document.unwrap().handle;
    let p1 = page(read(&f, &handle, None).await.unwrap());
    assert_eq!(p1.text.chars().count(), 20_000);
    assert_eq!((p1.total, p1.next_offset), (20_010, Some(20_000)));
    let p2 = page(read(&f, &handle, Some(20_000)).await.unwrap());
    assert_eq!(p2.text, "é😀".repeat(5));
    assert_eq!(p2.next_offset, None);
}

#[tokio::test]
async fn read_unknown_invalid_and_ambiguous_handles() {
    let f = fixture().await;
    seed_handles(&f).await;
    assert_eq!(
        read_err(&f, "n:zzzzzz", None).await,
        "error: invalid input (1 issue)\n- handle: unknown_handle: n:zzzzzz matches nothing"
    );
    assert_eq!(
        read_err(&f, "n:abcdef", None).await,
        "error: invalid input (1 issue)\n- handle: ambiguous_handle: n:abcdef matches 2: n:abcdef0 Ana Ruiz [Person], n:abcdef1 Anxiety [Person]"
    );
    assert!(
        read_err(&f, "x:abc", None)
            .await
            .contains("- handle: invalid_handle:")
    );
}

#[tokio::test]
async fn long_card_pages_reach_every_document() {
    let f = fixture().await;
    let pad = "padding word ".repeat(12);
    let mut handle = String::new();
    for i in 0..300 {
        let out = ok(
            &f,
            json!({"text": format!("{i:03} {pad}"), "entities": [{"type": "Person", "name": "Ana Ruiz"}]}),
        )
        .await;
        handle = out.nodes[0].handle.clone();
    }
    let card = node(read(&f, &handle, None).await.unwrap());
    assert_eq!(card.docs.len(), 300);
    let mut offset = 0;
    let mut lines = Vec::new();
    loop {
        let shown = render::node_card(&card, offset).unwrap();
        assert!(shown.chars().count() <= 10_000);
        lines.extend(shown.lines().map(str::to_owned));
        let marker = format!("→ more: read {} offset ", card.handle);
        let Some(next) = shown.lines().last().unwrap().strip_prefix(&marker) else {
            break;
        };
        let next: u32 = next.parse().unwrap();
        assert!(next > offset);
        offset = next;
    }
    assert!(offset > 0);
    for doc in &card.docs {
        let prefix = format!("{} ", doc.handle);
        assert_eq!(lines.iter().filter(|l| l.starts_with(&prefix)).count(), 1);
    }
}

#[tokio::test]
async fn render_remember_line_variants() {
    let node = |h: &str, n: &str, t: NodeType, s: NodeStatus| NodeOutcome {
        handle: h.into(),
        name: n.into(),
        node_type: t,
        status: s,
    };
    let full = RememberOutcome {
        document: Some(DocOutcome {
            handle: "d:x4b8tq".into(),
            status: DocStatus::New,
        }),
        nodes: vec![
            node("n:7kq2m9", "Ana Ruiz", NodeType::Person, NodeStatus::New),
            node("n:90fe1k", "Anxiety", NodeType::Theme, NodeStatus::Updated),
        ],
        links_new: 1,
        links_updated: 1,
        links_unchanged: 0,
        possible_duplicates: vec![],
    };
    assert_eq!(
        render::remember_line(&full),
        "ok · doc d:x4b8tq new · nodes n:7kq2m9 Ana Ruiz [Person] new, n:90fe1k Anxiety [Theme] updated · links 1 new, 1 updated"
    );
    let dup = RememberOutcome {
        document: Some(DocOutcome {
            handle: "d:x4b8tq".into(),
            status: DocStatus::Duplicate,
        }),
        nodes: vec![],
        links_new: 0,
        links_updated: 0,
        links_unchanged: 0,
        possible_duplicates: vec![],
    };
    assert_eq!(render::remember_line(&dup), "ok · doc d:x4b8tq duplicate");
    let nodes_only = RememberOutcome {
        document: None,
        nodes: vec![node(
            "n:7kq2m9",
            "Ana Ruiz",
            NodeType::Person,
            NodeStatus::Unchanged,
        )],
        links_new: 0,
        links_updated: 0,
        links_unchanged: 2,
        possible_duplicates: vec![],
    };
    assert_eq!(
        render::remember_line(&nodes_only),
        "ok · nodes n:7kq2m9 Ana Ruiz [Person] unchanged · links 2 unchanged"
    );
}

#[test]
fn render_error_blocks() {
    let issue = |path: &str, code, message: &str| FieldError {
        path: path.into(),
        code,
        message: message.into(),
    };
    let two = ToolError::Invalid(vec![
        issue(
            "entities[0].type",
            ErrorCode::UnknownType,
            "\"Persn\" is not a node type",
        ),
        issue(
            "entities[1].summary",
            ErrorCode::TooLong,
            "2412 chars (max 2000)",
        ),
    ]);
    assert_eq!(
        render::error_block(&two),
        "error: invalid input (2 issues)\n- entities[0].type: unknown_type: \"Persn\" is not a node type\n- entities[1].summary: too_long: 2412 chars (max 2000)"
    );
    let error_ref = Uuid::nil();
    assert_eq!(
        render::error_block(&ToolError::Internal { error_ref }),
        format!("error: internal: storage failure, nothing was written (ref {error_ref})")
    );
}

#[tokio::test]
async fn semantic_off_reports_no_possible_duplicates() {
    let f = fixture().await;
    let summary = "Hands-on craft with clay, kilns and glazes.";
    ok(&f, json!({"text": "First.", "entities": [{"type": "Theme", "name": "Pottery", "summary": summary}]})).await;
    let out = ok(&f, json!({"text": "Second.", "entities": [{"type": "Theme", "name": "Ceramics", "summary": summary}]})).await;
    assert!(out.possible_duplicates.is_empty());
    assert!(!render::remember_line(&out).contains("possible duplicates"));
}

#[tokio::test]
async fn local_writes_stamp_their_change_hlc_and_device() {
    use hippocampus::schemas::UpdatePersonaInput;
    let f = fixture().await;
    ok(
        &f,
        json!({"text": "Met Ana Ruiz.", "entities": [{"type": "Person", "name": "Ana Ruiz", "summary": "Close friend."}]}),
    )
    .await;
    f.svc
        .update_persona(
            UpdatePersonaInput {
                section: "identity".into(),
                content: "Calm and curious.".into(),
                base_rev: Hlc::ZERO.encode(),
            },
            "claude-code",
        )
        .await
        .unwrap();
    let stamps: Vec<(String, String, String)> =
        sqlx::query_as("SELECT field, hlc, device_id FROM stamps ORDER BY field")
            .fetch_all(&f.pool)
            .await
            .unwrap();
    let fields: Vec<&str> = stamps.iter().map(|s| s.0.as_str()).collect();
    assert_eq!(fields, ["content", "create", "summary"]);
    for (field, entity, op) in [
        ("summary", "node", "create"),
        ("content", "persona", "set"),
        ("create", "document", "create"),
    ] {
        let (hlc, device): (String, String) =
            sqlx::query_as("SELECT hlc, device_id FROM changes WHERE entity = ?1 AND op = ?2")
                .bind(entity)
                .bind(op)
                .fetch_one(&f.pool)
                .await
                .unwrap();
        let stamp = stamps.iter().find(|s| s.0 == field).unwrap();
        assert_eq!((&stamp.1, &stamp.2), (&hlc, &device), "{field}");
    }
}

const THREAD: &str = "Fix the invented shed roof";

fn said(text: &str, entity: Value) -> Value {
    json!({"text": text, "author": "user", "entities": [entity]})
}

fn status(name: &str, value: &str) -> Value {
    json!({"type": "OpenThread", "name": name, "status": value})
}

async fn seed_thread(f: &Fixture) -> String {
    let out = ok(
        f,
        json!({
            "text": "The shed roof leaks again.",
            "entities": [
                {"type": "OpenThread", "name": THREAD, "aliases": ["roof job"], "summary": "Leaks."},
                {"type": "Person", "name": "Bea Soto"}
            ],
            "links": [{"from": THREAD, "type": "involves", "to": "Bea Soto"}]
        }),
    )
    .await;
    out.nodes[0].handle.clone()
}

async fn v3_hlcs(f: &Fixture) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT hlc FROM changes WHERE entity = 'node' AND op = 'update' \
         AND json_extract(payload, '$.v') = 3 ORDER BY hlc",
    )
    .fetch_all(&f.pool)
    .await
    .unwrap()
}

async fn stated(f: &Fixture) -> (Option<String>, Option<i64>) {
    sqlx::query_as("SELECT thread_status, thread_stated_at FROM nodes WHERE name = ?1")
        .bind(THREAD)
        .fetch_one(&f.pool)
        .await
        .unwrap()
}

fn hlc_ms(encoded: &str) -> i64 {
    encoded.split('.').next().unwrap().parse().unwrap()
}

async fn everything(f: &Fixture) -> String {
    crate::replica::dump_path(&f._dir.path().join("data").join("h.db")).await
}

#[tokio::test]
async fn close_and_reopen_by_handle_name_and_alias_keep_the_node() {
    let f = fixture().await;
    let handle = seed_thread(&f).await;
    let before = node(read(&f, &handle, None).await.unwrap());
    assert_eq!(before.closed_on, None);
    assert!(v3_hlcs(&f).await.is_empty());
    ok(
        &f,
        said(
            "Still thinking about it.",
            json!({"type": "OpenThread", "name": THREAD}),
        ),
    )
    .await;
    assert!(v3_hlcs(&f).await.is_empty());
    assert_eq!(stated(&f).await, (None, None));

    let by_handle = json!({"type": "OpenThread", "ref": handle, "status": "closed"});
    let out = ok(&f, said("The roof is fixed.", by_handle)).await;
    assert_eq!(out.nodes[0].status, NodeStatus::Updated);
    let closed = node(read(&f, &handle, None).await.unwrap());
    let date = closed.closed_on.clone().expect("closed date");
    assert!(
        render::node_card(&closed, 0)
            .unwrap()
            .starts_with(&format!("{handle} {THREAD} [OpenThread] closed {date}\n"))
    );

    ok(&f, said("It leaks again.", status("roof job", "open"))).await;
    let after = node(read(&f, &handle, None).await.unwrap());
    assert_eq!(after.closed_on, None);
    assert!(!render::node_card(&after, 0).unwrap().contains(" closed "));
    assert_eq!(
        (&after.name, &after.summary, &after.aliases, &after.edges),
        (
            &before.name,
            &before.summary,
            &before.aliases,
            &before.edges
        )
    );
    assert!(before.docs.iter().all(|d| after.docs.contains(d)));

    ok(&f, said("Done for good.", status(THREAD, "closed"))).await;
    assert_eq!(stated(&f).await.0.as_deref(), Some("closed"));
    assert_eq!(v3_hlcs(&f).await.len(), 3);
}

#[tokio::test]
async fn confirming_records_again_even_with_saved_words() {
    let f = fixture().await;
    seed_thread(&f).await;
    let elsewhere = "I keep putting the roof off.";
    ok(
        &f,
        said(elsewhere, json!({"type": "Person", "name": "Bea Soto"})),
    )
    .await;

    let mut last = String::new();
    for _ in 0..3 {
        let out = ok(&f, said(elsewhere, status(THREAD, "open"))).await;
        assert_eq!(out.document.unwrap().status, DocStatus::Duplicate);
        let hlcs = v3_hlcs(&f).await;
        let newest = hlcs.last().unwrap().clone();
        assert!(newest > last, "{newest} after {last}");
        let stamp: String = sqlx::query_scalar("SELECT hlc FROM stamps WHERE field = 'status'")
            .fetch_one(&f.pool)
            .await
            .unwrap();
        assert_eq!(stamp, newest);
        assert_eq!(
            stated(&f).await,
            (Some("open".into()), Some(hlc_ms(&newest)))
        );
        last = newest;
    }
    assert_eq!(v3_hlcs(&f).await.len(), 3);

    ok(&f, said("The roof is fixed.", status(THREAD, "closed"))).await;
    let closed = v3_hlcs(&f).await.pop().unwrap();
    let out = ok(&f, said(elsewhere, status(THREAD, "open"))).await;
    assert_eq!(out.document.unwrap().status, DocStatus::Duplicate);
    let hlcs = v3_hlcs(&f).await;
    let newest = hlcs.last().unwrap();
    assert!(*newest > closed, "{newest} after {closed}");
    assert_eq!(
        stated(&f).await,
        (Some("open".into()), Some(hlc_ms(newest)))
    );
    assert_eq!(hlcs.len(), 5);
}

#[tokio::test]
async fn closing_a_closed_thread_keeps_its_date_and_saves_the_words() {
    let f = fixture().await;
    seed_thread(&f).await;
    ok(&f, said("The roof is fixed.", status(THREAD, "closed"))).await;
    let first = stated(&f).await;
    let docs = count(&f.pool, "documents").await;
    let out = ok(
        &f,
        said("Yes, that roof is done.", status(THREAD, "closed")),
    )
    .await;
    assert_eq!(out.nodes[0].status, NodeStatus::Unchanged);
    assert_eq!(count(&f.pool, "documents").await, docs + 1);
    assert_eq!(stated(&f).await, first);
    assert_eq!(v3_hlcs(&f).await.len(), 1);
}

#[tokio::test]
async fn invalid_status_calls_report_one_field_and_write_nothing() {
    use ErrorCode::*;
    let f = fixture().await;
    let thread = seed_thread(&f).await;
    let other = ok(&f, json!({"entities": [{"type": "Theme", "name": "Rest"}]})).await;
    let other = other.nodes[0].handle.clone();
    let before = everything(&f).await;

    let at = "entities[0].status";
    let with = |author: Value, entity: Value| {
        let mut v = json!({"text": "Invented words.", "entities": [entity]});
        if !author.is_null() {
            v["author"] = author;
        }
        v
    };
    let user = |entity: Value| with(json!("user"), entity);
    let close = || status(THREAD, "closed");
    let cases = [
        (user(status(THREAD, "done")), at, UnknownType),
        (
            user(json!({"type": "Goal", "name": "Sail", "status": "closed"})),
            at,
            TypeMismatch,
        ),
        (
            json!({"author": null, "entities": [close()]}),
            at,
            FieldWithoutText,
        ),
        (with(Value::Null, close()), at, UserOnly),
        (with(json!("agent"), close()), at, UserOnly),
        (with(json!("robot"), close()), "author", UnknownType),
        (user(status("No such thread", "closed")), at, UnknownThread),
        (
            user(json!({"type": "OpenThread", "ref": "n:zzzzzz", "status": "closed"})),
            "entities[0]",
            UnknownHandle,
        ),
        (
            user(json!({"type": "OpenThread", "ref": other, "status": "closed"})),
            "entities[0]",
            TypeMismatch,
        ),
        (
            user(json!({"type": "Opn", "name": THREAD, "status": "closed"})),
            "entities[0].type",
            UnknownType,
        ),
    ];
    for (input, path, code) in cases {
        let got = rejected(&f, input.clone()).await;
        assert_eq!(got, [(path.to_owned(), code)], "{input}");
    }

    for second in [
        status(THREAD, "open"),
        json!({"type": "OpenThread", "ref": thread, "status": "closed"}),
        status("roof job", "closed"),
    ] {
        let input = json!({"text": "Twice.", "author": "user", "entities": [close(), second]});
        let got = rejected(&f, input).await;
        assert_eq!(got, [("entities[1]".to_owned(), DuplicateEntity)]);
    }

    let mixed = json!({
        "text": "One good, one bad.", "author": "user",
        "entities": [close(), status("No such thread", "open")]
    });
    let got = rejected(&f, mixed).await;
    assert_eq!(got, [("entities[1].status".to_owned(), UnknownThread)]);
    assert_eq!(everything(&f).await, before);
}

#[tokio::test]
async fn failed_write_leaves_no_document_summary_or_state() {
    let f = fixture().await;
    seed_thread(&f).await;
    sqlx::query(
        "CREATE TRIGGER boom BEFORE INSERT ON edges BEGIN SELECT RAISE(ABORT,'boom'); END;",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    let before = everything(&f).await;
    let input = json!({
        "text": "The roof is fixed at last.", "author": "user",
        "entities": [
            {"type": "OpenThread", "name": THREAD, "status": "closed", "summary": "Fixed."},
            {"type": "Theme", "name": "Rest"}
        ],
        "links": [{"from": THREAD, "type": "related_to", "to": "Rest"}]
    });
    let err = f.svc.remember(inp(input), "claude-code").await.unwrap_err();
    assert!(matches!(err, ServiceError::Storage(_)));
    assert_eq!(everything(&f).await, before);
}

#[tokio::test]
async fn statement_time_is_the_records_hlc_not_the_wall_clock() {
    use hippocampus::domain::Change;
    use hippocampus::domain::change::{NodeFields, NodeSet, PAYLOAD_V};
    let f = fixture().await;
    seed_thread(&f).await;
    let id: Uuid = sqlx::query_scalar("SELECT id FROM nodes WHERE name = ?1")
        .bind(THREAD)
        .fetch_one(&f.pool)
        .await
        .unwrap();
    let wall = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let summary = NodeSet {
        v: PAYLOAD_V,
        set: NodeFields {
            summary: Some("From a peer.".into()),
            ..NodeFields::default()
        },
    };
    let peer = crate::replica::rec(
        1,
        "peer",
        wall + 3_600_000,
        0,
        Change::NodeUpdate(id, summary),
    );
    f.svc.apply(&[peer]).await.unwrap();
    ok(&f, said("The roof is fixed.", status(THREAD, "closed"))).await;

    let hlc = v3_hlcs(&f).await.pop().unwrap();
    assert!(hlc_ms(&hlc) >= (wall + 3_600_000) as i64);
    assert_eq!(stated(&f).await.1, Some(hlc_ms(&hlc)));
}
