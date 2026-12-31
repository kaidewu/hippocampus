use std::sync::Arc;

use hippocampus::domain::{Author, ErrorCode, NodeType, ThreadStatement, ThreadStatus, fold};
use hippocampus::recall::filter::SearchFilter;
use hippocampus::recall::score::{Params, rank};
use hippocampus::schemas::{RecallInput, RecallOutput, RememberInput, SearchResponse};
use hippocampus::services::{MemoryService, RecallService, SemanticService, ServiceError};
use hippocampus::storage::Storage;
use hippocampus::storage::sqlite::SqliteStorage;
use serde_json::{Value, json};
use tempfile::TempDir;

struct Fixture {
    storage: Arc<SqliteStorage>,
    memory: MemoryService,
    recall: RecallService,
    _dir: TempDir,
}

async fn fixture() -> Fixture {
    let dir = TempDir::new().unwrap();
    let storage = Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let dynamic: Arc<dyn Storage> = storage.clone();
    let semantic = Arc::new(SemanticService::off());
    let memory = MemoryService::open(dynamic.clone(), semantic.clone())
        .await
        .unwrap();
    let recall = RecallService::open(dynamic, semantic).await.unwrap();
    Fixture {
        storage,
        memory,
        recall,
        _dir: dir,
    }
}

async fn remember(f: &Fixture, v: Value) -> Vec<String> {
    let input: RememberInput = serde_json::from_value(v).unwrap();
    let out = f.memory.remember(input, "test").await.unwrap();
    out.nodes.into_iter().map(|n| n.handle).collect()
}

fn input(query: &str, focus: &[&str], max_chars: Option<u32>) -> RecallInput {
    RecallInput {
        query: query.to_owned(),
        focus: focus.iter().map(|s| (*s).to_owned()).collect(),
        max_chars,
    }
}

async fn recall(f: &Fixture, query: &str, focus: &[&str]) -> RecallOutput {
    f.recall.recall(input(query, focus, None)).await.unwrap()
}

fn names(out: &RecallOutput) -> Vec<&str> {
    out.nodes.iter().map(|n| n.name.as_str()).collect()
}

fn issues(r: Result<RecallOutput, ServiceError>) -> Vec<(String, ErrorCode)> {
    match r.unwrap_err() {
        ServiceError::Invalid(v) => v.into_iter().map(|f| (f.path, f.code)).collect(),
        other => panic!("expected Invalid, got {other:?}"),
    }
}

#[tokio::test]
async fn alias_in_query_pins_node_first() {
    let f = fixture().await;
    remember(
        &f,
        json!({
            "text": "A tonight note about the weekend plan.",
            "entities": [
                {"type": "Theme", "name": "Evening Plan", "summary": "A tonight note for the weekend."},
                {"type": "Theme", "name": "Pottery", "aliases": ["ceramica"], "summary": "Weekend hobby."}
            ]
        }),
    )
    .await;
    let out = recall(&f, "tonight note, remind me of ceramica", &[]).await;
    assert_eq!(out.nodes[0].name, "Pottery", "{:?}", names(&out));
    assert!(names(&out).contains(&"Evening Plan"));
}

#[tokio::test]
async fn focus_returns_neighbours_and_latest_two_docs_first() {
    let f = fixture().await;
    let mut ana = String::new();
    for (i, month) in ["2026-01", "2026-02", "2026-03"].iter().enumerate() {
        let handles = remember(
            &f,
            json!({
                "text": format!("Entry number {i} about an ordinary afternoon."),
                "occurred_at": month,
                "entities": [{"type": "Person", "name": "Ana Ruiz"}]
            }),
        )
        .await;
        ana = handles[0].clone();
    }
    remember(
        &f,
        json!({
            "entities": [{"type": "Person", "ref": ana}, {"type": "Theme", "name": "Pottery"}],
            "links": [{"from": ana, "type": "attends", "to": "Pottery"}]
        }),
    )
    .await;
    let out = recall(&f, "zzunmatched", &[&ana]).await;
    assert_eq!(out.nodes[0].name, "Ana Ruiz");
    assert!(names(&out).contains(&"Pottery"));
    assert_eq!(out.links.len(), 1);
    let dates: Vec<&str> = out.docs.iter().map(|d| d.date.as_str()).collect();
    assert_eq!(&dates[..2], ["2026-03", "2026-02"], "{dates:?}");
}

#[tokio::test]
async fn hub_and_self_are_never_traversed() {
    let f = fixture().await;
    let mut entities = vec![
        json!({"type": "Person", "name": "Pia Lund"}),
        json!({"type": "Theme", "name": "Hubworld"}),
        json!({"type": "Self", "name": "Lior Brandt"}),
        json!({"type": "Person", "name": "Quin Moss"}),
        json!({"type": "Person", "name": "Rae Vale"}),
    ];
    let mut links = vec![
        json!({"from": "Pia Lund", "type": "related_to", "to": "Hubworld"}),
        json!({"from": "Lior Brandt", "type": "knows", "to": "Quin Moss"}),
        json!({"from": "Lior Brandt", "type": "knows", "to": "Rae Vale"}),
    ];
    for c in 'a'..='y' {
        let name = format!("Leaf {c}x");
        entities.push(json!({"type": "Theme", "name": name}));
        links.push(json!({"from": "Hubworld", "type": "related_to", "to": name}));
    }
    remember(&f, json!({"entities": entities, "links": links})).await;

    let out = recall(&f, "Pia Lund", &[]).await;
    assert!(names(&out).contains(&"Hubworld"), "{:?}", names(&out));
    assert!(!names(&out).iter().any(|n| n.starts_with("Leaf")));

    let out = recall(&f, "Quin Moss", &[]).await;
    assert_eq!(out.nodes[0].name, "Quin Moss");
    assert!(!names(&out).contains(&"Rae Vale"), "{:?}", names(&out));
}

#[tokio::test]
async fn remember_after_open_is_seen_by_next_recall() {
    let f = fixture().await;
    assert!(recall(&f, "Bea Soto", &[]).await.nodes.is_empty());
    let before = f.storage.commit_generation();
    remember(
        &f,
        json!({"entities": [{"type": "Person", "name": "Bea Soto"}]}),
    )
    .await;
    assert!(f.storage.commit_generation() > before);
    assert_eq!(recall(&f, "Bea Soto", &[]).await.nodes[0].name, "Bea Soto");
}

#[tokio::test]
async fn dropped_write_does_not_bump_generation() {
    let f = fixture().await;
    let before = f.storage.commit_generation();
    drop(f.storage.begin_write().await.unwrap());
    assert_eq!(f.storage.commit_generation(), before);
    assert!(recall(&f, "anything", &[]).await.nodes.is_empty());
}

#[tokio::test]
async fn validation_reports_codes_and_paths() {
    let f = fixture().await;
    let go = |i: RecallInput| f.recall.recall(i);
    assert_eq!(
        issues(go(input("  ", &[], None)).await),
        [("query".into(), ErrorCode::Empty)]
    );
    assert_eq!(
        issues(go(input(&"a".repeat(1_001), &[], None)).await),
        [("query".into(), ErrorCode::TooLong)]
    );
    let six = ["n:abcdef"; 6];
    let got = issues(go(input("x", &six, None)).await);
    assert!(
        got.contains(&("focus".into(), ErrorCode::TooMany)),
        "{got:?}"
    );
    assert_eq!(
        issues(go(input("x", &["d:abcdef"], None)).await),
        [("focus[0]".into(), ErrorCode::InvalidHandle)]
    );
    assert_eq!(
        issues(go(input("x", &["nope"], None)).await),
        [("focus[0]".into(), ErrorCode::InvalidHandle)]
    );
    assert_eq!(
        issues(go(input("x", &["n:abcdef"], None)).await),
        [("focus[0]".into(), ErrorCode::UnknownHandle)]
    );
}

#[tokio::test]
async fn max_chars_default_and_clamp() {
    let f = fixture().await;
    for (given, want) in [(None, 20_000), (Some(1), 2_000), (Some(99_999), 48_000)] {
        let out = f.recall.recall(input("x", &[], given)).await.unwrap();
        assert_eq!(out.max_chars, want);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reads_proceed_while_writes_force_rebuilds() {
    let f = Arc::new(fixture().await);
    let readers: Vec<_> = (0..6)
        .map(|_| {
            let f = f.clone();
            tokio::spawn(async move {
                for _ in 0..20 {
                    f.recall.recall(input("Zed", &[], None)).await.unwrap();
                }
            })
        })
        .collect();
    for i in 0..5 {
        remember(
            &f,
            json!({"entities": [{"type": "Person", "name": format!("Zed Example {i}")}]}),
        )
        .await;
    }
    for r in readers {
        r.await.unwrap();
    }
    assert!(!recall(&f, "Zed Example 4", &[]).await.nodes.is_empty());
}

#[tokio::test]
async fn prepare_then_rank_matches_recall_at_order() {
    const NOW: i64 = 1_800_000_000_000;
    let f = fixture().await;
    for (text, entities) in [
        (
            "Pottery class on Monday with the studio group.",
            json!([
                {"type": "Theme", "name": "Pottery", "summary": "Weekend hobby."},
                {"type": "Theme", "name": "Studio Group", "summary": "Pottery studio group."}
            ]),
        ),
        (
            "Pottery glaze notes from the studio.",
            json!([{"type": "Theme", "name": "Glaze", "summary": "Pottery glaze notes."}]),
        ),
        (
            "Garden pottery planters for the balcony.",
            json!([{"type": "Theme", "name": "Balcony", "summary": "Garden planters."}]),
        ),
    ] {
        remember(&f, json!({"text": text, "entities": entities})).await;
    }
    let q = input("pottery studio", &[], None);
    let out = f
        .recall
        .recall_at(input("pottery studio", &[], None), NOW)
        .await
        .unwrap();
    let prep = f.recall.prepare_at(&q).await.unwrap();
    let ranked = rank(
        &prep.ix,
        &prep.pins,
        &prep.focus,
        &prep.fts,
        prep.vector.as_ref(),
        NOW,
        &Params::DEFAULT,
    );
    let node_names: Vec<&str> = ranked
        .nodes
        .iter()
        .map(|(n, _)| prep.ix.nodes[*n as usize].name.as_str())
        .collect();
    assert!(node_names.len() > 1);
    assert_eq!(node_names, names(&out));
    let doc_nodes: Vec<Vec<&str>> = ranked
        .docs
        .iter()
        .map(|(d, _)| {
            prep.ix
                .doc_nodes(*d)
                .iter()
                .map(|n| prep.ix.nodes[*n as usize].name.as_str())
                .collect()
        })
        .collect();
    assert_eq!(doc_nodes.len(), out.docs.len());
    assert!(doc_nodes.len() > 1);
    for (got, want) in doc_nodes.iter().zip(&out.docs) {
        assert_eq!(got, &want.node_names);
    }
}

const SEARCH_NOW: i64 = 1_800_000_000_000;

fn only_author(author: Author) -> SearchFilter {
    SearchFilter {
        author: Some(author),
        ..Default::default()
    }
}

async fn search(f: &Fixture, q: &str, filter: &SearchFilter) -> SearchResponse {
    f.recall.search_at(q, filter, SEARCH_NOW).await.unwrap()
}

#[tokio::test]
async fn search_without_filters_matches_recall_order() {
    let f = fixture().await;
    for (text, name) in [
        ("Pottery class on Monday with the studio group.", "Pottery"),
        ("Pottery glaze notes from the studio.", "Glaze"),
        ("Garden pottery planters for the balcony.", "Balcony"),
    ] {
        let entity = json!([{"type": "Theme", "name": name, "summary": "Pottery notes."}]);
        remember(&f, json!({"text": text, "entities": entity})).await;
    }
    let q = "pottery studio";
    let recalled = f
        .recall
        .recall_at(input(q, &[], None), SEARCH_NOW)
        .await
        .unwrap();
    let found = search(&f, q, &SearchFilter::default()).await;
    assert!(found.nodes.len() > 1 && found.docs.len() > 1);
    let rn: Vec<&str> = recalled.nodes.iter().map(|n| n.handle.as_str()).collect();
    let sn: Vec<&str> = found.nodes.iter().map(|n| n.handle.as_str()).collect();
    assert_eq!(rn[..rn.len().min(50)], sn[..]);
    let rd: Vec<&str> = recalled.docs.iter().map(|d| d.handle.as_str()).collect();
    let sd: Vec<&str> = found.docs.iter().map(|d| d.handle.as_str()).collect();
    assert_eq!(rd[..rd.len().min(50)], sd[..]);
}

#[tokio::test]
async fn search_doc_filter_survives_floor() {
    let f = fixture().await;
    remember(
        &f,
        json!({
            "text": "Sam stopped at the barn today.", "author": "agent", "occurred_at": "2026-12",
            "entities": [
                {"type": "Person", "name": "Sam", "summary": "A friend."},
                {"type": "Place", "name": "Barn", "summary": "A barn."}
            ],
            "links": [{"from": "Sam", "type": "visits", "to": "Barn"}]
        }),
    )
    .await;
    remember(
        &f,
        json!({
            "entities": [
                {"type": "Place", "name": "Barn", "summary": "A barn."},
                {"type": "Place", "name": "Cove", "summary": "A cove."}
            ],
            "links": [{"from": "Barn", "type": "near", "to": "Cove"}]
        }),
    )
    .await;
    remember(
        &f,
        json!({
            "text": "Quiet afternoon by the water, nothing more.", "author": "user",
            "occurred_at": "2015",
            "entities": [{"type": "Place", "name": "Cove", "summary": "A cove."}]
        }),
    )
    .await;
    let plain = search(&f, "sam", &SearchFilter::default()).await;
    assert!(!plain.docs.is_empty());
    assert!(plain.docs.iter().all(|d| d.author == Author::Agent));
    let filtered = search(&f, "sam", &only_author(Author::User)).await;
    assert_eq!(filtered.docs.len(), 1);
    assert!(filtered.docs[0].excerpt.contains("Quiet afternoon"));
}

#[tokio::test]
async fn search_overfetch_finds_starved_doc() {
    let f = fixture().await;
    for i in 0..55 {
        let text = format!("kiln visit {i} brought ember{i}x");
        remember(&f, json!({"text": text, "author": "agent"})).await;
    }
    let filler: Vec<String> = (0..120).map(|i| format!("filler{i}w")).collect();
    let long = format!("{} kiln {}", filler[..60].join(" "), filler[60..].join(" "));
    remember(&f, json!({"text": long, "author": "user"})).await;

    let terms = ["kiln".to_owned()];
    let wide = f.storage.fts_documents(&terms, 500).await.unwrap();
    let narrow = f.storage.fts_documents(&terms, 50).await.unwrap();
    assert_eq!(wide.len(), 56);
    let mut user_doc = None;
    for id in &wide {
        if f.storage.document(*id).await.unwrap().unwrap().author == Author::User {
            user_doc = Some(*id);
        }
    }
    assert!(!narrow.contains(&user_doc.unwrap()));

    let plain = search(&f, "kiln", &SearchFilter::default()).await;
    assert!(plain.docs.iter().all(|d| d.author == Author::Agent));
    let found = search(&f, "kiln", &only_author(Author::User)).await;
    assert_eq!(found.docs.len(), 1);
    assert_eq!(found.docs[0].author, Author::User);
}

#[tokio::test]
async fn search_type_filter_overfetches_nodes() {
    let f = fixture().await;
    for chunk in 0..6 {
        let entities: Vec<Value> = (0..10)
            .map(|i| json!({"type": "Theme", "name": format!("Kiln Study {chunk}x{i}"), "summary": "Kiln."}))
            .collect();
        remember(&f, json!({"entities": entities})).await;
    }
    let summary = format!("{} kiln {}", "clay ".repeat(40), "glaze ".repeat(40));
    let handles = remember(
        &f,
        json!({"entities": [{"type": "Brand", "name": "Fireworks Maker", "summary": summary}]}),
    )
    .await;
    let key = handles[0].trim_start_matches("n:");
    let brand = f.storage.nodes_by_prefix(key).await.unwrap()[0].id;
    let terms = ["kiln".to_owned()];
    let narrow = f.storage.fts_nodes(&terms, 50).await.unwrap();
    let wide = f.storage.fts_nodes(&terms, 500).await.unwrap();
    assert!(wide.contains(&brand) && !narrow.contains(&brand));

    let plain = search(&f, "kiln", &SearchFilter::default()).await;
    assert!(plain.nodes.iter().all(|n| n.name != "Fireworks Maker"));
    let filter = SearchFilter {
        node_type: Some(NodeType::Brand),
        ..Default::default()
    };
    let found = search(&f, "kiln", &filter).await;
    assert_eq!(found.nodes.len(), 1);
    assert_eq!(found.nodes[0].name, "Fireworks Maker");
}

#[tokio::test]
async fn search_facets_distinct_sorted() {
    let f = fixture().await;
    assert_eq!(f.recall.search_facets().await.unwrap().clients.len(), 0);
    for (text, lang, client) in [
        ("first note", "en", "zeta-cli"),
        ("segunda nota", "es", "alpha-cli"),
        ("third note", "en", "alpha-cli"),
    ] {
        let input: RememberInput =
            serde_json::from_value(json!({"text": text, "lang": lang})).unwrap();
        f.memory.remember(input, client).await.unwrap();
    }
    let facets = f.recall.search_facets().await.unwrap();
    assert_eq!(facets.clients, ["alpha-cli", "zeta-cli"]);
    assert_eq!(facets.langs, ["en", "es"]);
}

#[tokio::test]
async fn forced_nodes_counts_pins_and_focus_once() {
    let f = fixture().await;
    let handles = remember(
        &f,
        json!({"entities": [
            {"type": "Theme", "name": "Pottery", "aliases": ["ceramica"], "summary": "Weekend hobby."},
            {"type": "Theme", "name": "Glazing", "summary": "Pottery glazes."}
        ]}),
    )
    .await;
    let (pottery, glazing) = (handles[0].as_str(), handles[1].as_str());
    for (query, focus, want) in [
        ("ceramica", vec![], 1),
        ("glazes", vec![pottery], 1),
        ("ceramica", vec![glazing], 2),
        ("ceramica", vec![pottery], 1),
        ("weekend", vec![], 0),
    ] {
        let out = recall(&f, query, &focus).await;
        assert_eq!(
            out.forced_nodes,
            want,
            "{query} {focus:?} {:?}",
            names(&out)
        );
    }
}

#[tokio::test]
async fn text_only_document_anchors_on_a_hit() {
    let f = fixture().await;
    let filler = "quiet ".repeat(300);
    let gap = "quiet ".repeat(100);
    let text = format!("{filler}lantern {gap}harbor {filler}");
    remember(&f, json!({"text": text})).await;
    let out = recall(&f, "lantern harbor", &[]).await;
    let near: String = out.docs[0]
        .text
        .chars()
        .skip((out.docs[0].anchor as usize).saturating_sub(80))
        .take(160)
        .collect();
    assert!(
        near.contains("lantern") || near.contains("harbor"),
        "{near}"
    );
}

#[tokio::test]
async fn closing_a_thread_changes_only_the_mark() {
    let f = fixture().await;
    remember(
        &f,
        json!({
            "text": "The invented shed roof leaks near the kiln.",
            "entities": [
                {"type": "OpenThread", "name": "Fix the shed roof", "summary": "The roof leaks by the kiln."},
                {"type": "Theme", "name": "Kiln", "summary": "A kiln in the shed."}
            ]
        }),
    )
    .await;
    let ask = input("shed roof kiln", &[], None);
    let now = 1_800_000_000_000;
    let before = f.recall.recall_at(ask, now).await.unwrap();
    assert!(before.nodes.iter().all(|n| n.closed_on.is_none()));

    let mut tx = f.storage.begin_write().await.unwrap();
    let thread = tx
        .find_by_norm(NodeType::OpenThread, &fold("Fix the shed roof"))
        .await
        .unwrap()
        .unwrap()
        .id;
    let statement = ThreadStatement {
        status: ThreadStatus::Closed,
        at_ms: 0,
    };
    tx.set_thread_statement(thread, statement).await.unwrap();
    tx.commit().await.unwrap();

    let ask = input("shed roof kiln", &[], None);
    let mut after = f.recall.recall_at(ask, now).await.unwrap();
    let marked: Vec<_> = after
        .nodes
        .iter_mut()
        .filter_map(|n| n.closed_on.take().map(|d| (n.name.clone(), d)))
        .collect();
    assert_eq!(
        marked,
        [("Fix the shed roof".to_owned(), "1970-01-01".to_owned())]
    );
    assert_eq!(after, before);
}
