use std::collections::HashSet;
use std::sync::Arc;

use hippocampus::recall::chunk::{chunk_document, index_version};
use hippocampus::recall::text::{query_terms, word_spans};
use hippocampus::recall::{EmbedKind, EmbeddingEngine, ModelManager};
use hippocampus::schemas::SemanticState;
use hippocampus::schemas::{RecallInput, RecallOutput, RememberInput, RememberOutcome};
use hippocampus::services::{Indexer, MemoryService, RecallService, SemanticService};
use hippocampus::storage::Storage;
use hippocampus::storage::sqlite::SqliteStorage;
use serde_json::{Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

struct Node {
    name: &'static str,
    kind: &'static str,
    aliases: &'static [&'static str],
    summary: &'static str,
}

const PIANO: &str = "Piano lessons";

const NODES: [Node; 7] = [
    Node {
        name: "Ana Ruiz",
        kind: "Person",
        aliases: &[],
        summary: "Close friend from university who works as a nurse at the city hospital.",
    },
    Node {
        name: "Bea Soto",
        kind: "Person",
        aliases: &[],
        summary: "Neighbour who repaints old furniture and lends garden tools.",
    },
    Node {
        name: "Anxiety",
        kind: "Emotion",
        aliases: &[],
        summary: "Nervous tension and worry that builds before an exam or a big decision.",
    },
    Node {
        name: "Lisbon trip",
        kind: "Event",
        aliases: &[],
        summary: "Spring holiday in Portugal: trams, custard tarts and the ocean.",
    },
    Node {
        name: "Pottery",
        kind: "Theme",
        aliases: &["ceramica"],
        summary: "Shaping clay by hand, firing it and glazing bowls.",
    },
    Node {
        name: "Morning run",
        kind: "Routine",
        aliases: &[],
        summary: "Short jog along the river before breakfast every day.",
    },
    Node {
        name: PIANO,
        kind: "Routine",
        aliases: &[],
        summary: "",
    },
];

const PIANO_SUMMARY_ES: &str =
    "Clases semanales con una profesora jubilada: música, piano y escalas cada jueves.";

const DOCS: [&str; 5] = [
    "Hoy compré fresas, queso y pan en el mercado de la plaza, y la cena fue sencilla.",
    "Las obras de la calle no me dejaron dormir; el ruido empezó antes del amanecer.",
    "We walked along the beach at sunset and talked about the summer holidays.",
    "Finished the quarterly report and sent it to the team before lunch.",
    "Ensayo de la banda hasta tarde; ajustamos la guitarra y el ritmo de la última canción.",
];

const NODE_QUERIES: [(&str, &str); 3] = [
    ("amiga enfermera de la universidad", "Ana Ruiz"),
    ("nervios antes de un examen", "Anxiety"),
    ("weekly music classes with a retired teacher", PIANO),
];

const DOC_QUERIES: [(&str, usize); 2] = [
    ("bought strawberries, cheese, bread", 0),
    ("noisy construction kept me awake", 1),
];

struct Env {
    storage: Arc<dyn Storage>,
    pool: SqlitePool,
    _dir: TempDir,
}

async fn env() -> Env {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("h.db");
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&path).await.unwrap());
    let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    Env {
        storage,
        pool,
        _dir: dir,
    }
}

fn engine() -> Option<Arc<EmbeddingEngine>> {
    let dir = std::env::var("HIPPOCAMPUS_MODEL_DIR").ok()?;
    let paths = ModelManager::new(dir).verify().expect("model files verify");
    Some(Arc::new(
        EmbeddingEngine::load(&paths).expect("engine loads"),
    ))
}

async fn remember(memory: &MemoryService, v: Value) -> RememberOutcome {
    let input: RememberInput = serde_json::from_value(v).unwrap();
    memory.remember(input, "test").await.unwrap()
}

async fn writer(e: &Env) -> MemoryService {
    MemoryService::open(e.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap()
}

async fn semantic_on(e: &Env, engine: &Arc<EmbeddingEngine>) -> (Arc<SemanticService>, Indexer) {
    let v = index_version();
    let s = SemanticService::open(e.storage.as_ref(), Some(engine.clone()), &v)
        .await
        .unwrap();
    let s = Arc::new(s);
    (s.clone(), Indexer::new(e.storage.clone(), s, v))
}

async fn run_pass(ix: &Indexer) {
    let report = ix.pass(&CancellationToken::new()).await.unwrap();
    assert!(!report.cancelled);
}

async fn recall(svc: &RecallService, query: &str) -> RecallOutput {
    let input = RecallInput {
        query: query.to_owned(),
        focus: vec![],
        max_chars: None,
    };
    svc.recall(input).await.unwrap()
}

fn entity(n: &Node) -> Value {
    let mut e = json!({"type": n.kind, "name": n.name, "aliases": n.aliases});
    if !n.summary.is_empty() {
        e["summary"] = json!(n.summary);
    }
    e
}

fn summary_of(n: &Node) -> &'static str {
    if n.name == PIANO {
        PIANO_SUMMARY_ES
    } else {
        n.summary
    }
}

async fn seed_fixture(e: &Env) {
    let memory = writer(e).await;
    for n in &NODES {
        let out = remember(&memory, json!({"entities": [entity(n)]})).await;
        assert_eq!(out.nodes.len(), 1);
    }
    for text in DOCS {
        let out = remember(&memory, json!({"text": text})).await;
        assert!(out.document.is_some());
    }
    sqlx::query("UPDATE nodes SET summary = ? WHERE name = ?")
        .bind(PIANO_SUMMARY_ES)
        .bind(PIANO)
        .execute(&e.pool)
        .await
        .unwrap();
}

fn words(text: &str) -> HashSet<String> {
    word_spans(text).into_iter().map(|w| w.2).collect()
}

fn node_words(n: &Node) -> HashSet<String> {
    let all = [n.name, summary_of(n)].join(" ") + " " + &n.aliases.join(" ");
    words(&all)
}

#[test]
fn fixture_queries_share_no_term_with_distractors() {
    for (q, target) in NODE_QUERIES {
        let terms = query_terms(q);
        for n in NODES.iter().filter(|n| n.name != target) {
            let shared: Vec<_> = terms
                .iter()
                .filter(|t| node_words(n).contains(*t))
                .collect();
            assert!(shared.is_empty(), "{q:?} shares {shared:?} with {}", n.name);
        }
    }
    for (q, target) in DOC_QUERIES {
        let terms = query_terms(q);
        for (i, d) in DOCS.iter().enumerate().filter(|(i, _)| *i != target) {
            let shared: Vec<_> = terms.iter().filter(|t| words(d).contains(*t)).collect();
            assert!(shared.is_empty(), "{q:?} shares {shared:?} with doc {i}");
        }
    }
}

async fn margins(
    engine: &Arc<EmbeddingEngine>,
    set: &hippocampus::recall::vectors::VectorSet,
    q: &str,
) -> f32 {
    let v = engine.embed(EmbedKind::Query, &[q]).unwrap().remove(0);
    let top = set.top_nodes(&v, 2);
    top[0].1 - top[1].1
}

#[tokio::test]
#[ignore]
async fn cross_lingual_nodes_and_documents_rank_first() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    seed_fixture(&e).await;
    let (semantic, indexer) = semantic_on(&e, &engine).await;
    run_pass(&indexer).await;
    assert_eq!(semantic.state(), SemanticState::On);
    let svc = RecallService::open(e.storage.clone(), semantic.clone())
        .await
        .unwrap();
    for (q, target) in NODE_QUERIES {
        let out = recall(&svc, q).await;
        assert_eq!(out.semantic, SemanticState::On);
        assert_eq!(out.nodes[0].name, target, "{q}");
        let margin = margins(&engine, &semantic.vectors(), q).await;
        println!("node margin {margin:.3} for {target}");
        assert!(margin >= 0.05, "{target}: margin {margin}");
    }
    for (q, target) in DOC_QUERIES {
        let out = recall(&svc, q).await;
        assert_eq!(out.docs[0].text, DOCS[target], "{q}");
        let v = engine.embed(EmbedKind::Query, &[q]).unwrap().remove(0);
        let top = semantic.vectors().top_docs(&v, 2);
        let margin = top[0].cosine - top[1].cosine;
        println!("doc margin {margin:.3} for doc {target}");
        assert!(margin >= 0.05, "doc {target}: margin {margin}");
    }
}

#[tokio::test]
#[ignore]
async fn pending_recall_is_fts_only_until_the_first_pass() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    seed_fixture(&e).await;
    let (semantic, indexer) = semantic_on(&e, &engine).await;
    let svc = RecallService::open(e.storage.clone(), semantic.clone())
        .await
        .unwrap();
    let query = NODE_QUERIES[0].0;
    let before = recall(&svc, query).await;
    assert_eq!(before.semantic, SemanticState::Pending);
    assert!(before.nodes.iter().all(|n| n.name != "Ana Ruiz"));
    run_pass(&indexer).await;
    let after = recall(&svc, query).await;
    assert_eq!(after.semantic, SemanticState::On);
    assert_eq!(after.nodes[0].name, "Ana Ruiz");
}

const FILLER: &str =
    "The quarterly budget review covered invoices, vendors and payroll schedules.\n\n";
const SWIM: &str = "My first swimming lesson in the cold sea was at the old harbour. The instructor taught me to float, kick and breathe while the waves were freezing. I was shivering but proud that I finally swam across the bay. Afterwards we drank hot tea on the pier and laughed about how loudly I had gasped when the water touched my shoulders. The harbour smelled of salt and rope, and the swimming felt like a small victory over fear.\n\n";

#[tokio::test]
#[ignore]
async fn anchor_lands_in_the_best_chunk() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    let before = FILLER.repeat(32);
    let text = format!("{before}{SWIM}{}", FILLER.repeat(32));
    let mid = (before.chars().count() + SWIM.chars().count() / 2) as i64;
    let chunks = chunk_document(&text);
    assert!(chunks.len() >= 5, "{} chunks", chunks.len());
    remember(&writer(&e).await, json!({"text": text})).await;
    let (semantic, indexer) = semantic_on(&e, &engine).await;
    run_pass(&indexer).await;
    let svc = RecallService::open(e.storage.clone(), semantic)
        .await
        .unwrap();
    let out = recall(&svc, "aprender a nadar en agua fria del mar").await;
    assert_eq!(out.semantic, SemanticState::On);
    let anchor = i64::from(out.docs[0].anchor);
    assert!(
        (anchor - mid).abs() <= 700,
        "anchor {anchor}, topic middle {mid}"
    );
}

const CLAY: &str = "Shaping clay by hand, firing it in a kiln and glazing bowls.";

async fn live_memory(e: &Env, engine: &Arc<EmbeddingEngine>) -> (MemoryService, Indexer) {
    let (semantic, indexer) = semantic_on(e, engine).await;
    let memory = MemoryService::open(e.storage.clone(), semantic)
        .await
        .unwrap();
    (memory, indexer)
}

async fn count_nodes(e: &Env) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM nodes")
        .fetch_one(&e.pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore]
async fn near_duplicate_warns_with_the_existing_handle_and_never_merges() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    let (memory, indexer) = live_memory(&e, &engine).await;
    let first = remember(
        &memory,
        json!({"entities": [{"type": "Theme", "name": "Pottery", "aliases": ["ceramica"], "summary": CLAY}]}),
    )
    .await;
    assert!(first.possible_duplicates.is_empty());
    run_pass(&indexer).await;
    let summary = "Shaping clay by hand, firing it in a kiln and glazing bowls and cups.";
    let second = remember(
        &memory,
        json!({"entities": [{"type": "Theme", "name": "Ceramics", "summary": summary}]}),
    )
    .await;
    let dup = &second.possible_duplicates[0];
    println!("near-dup similarity {}%", dup.similarity);
    assert_eq!(second.possible_duplicates.len(), 1);
    assert_eq!(dup.existing, first.nodes[0].handle);
    assert_eq!(dup.handle, second.nodes[0].handle);
    assert_eq!(dup.name, "Pottery");
    assert!(dup.similarity >= 90);
    assert_eq!(count_nodes(&e).await, 2);
}

#[tokio::test]
#[ignore]
async fn near_duplicate_warns_across_types() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    let (memory, indexer) = live_memory(&e, &engine).await;
    let summary = "Nervous tension and worry that builds before an exam or a big decision.";
    remember(
        &memory,
        json!({"entities": [{"type": "Emotion", "name": "Anxiety", "summary": summary}]}),
    )
    .await;
    run_pass(&indexer).await;
    let again = remember(
        &memory,
        json!({"entities": [{"type": "Theme", "name": "Anxiety", "summary": summary}]}),
    )
    .await;
    println!(
        "cross-type similarity {}%",
        again.possible_duplicates[0].similarity
    );
    assert_eq!(again.possible_duplicates.len(), 1);
    assert_eq!(count_nodes(&e).await, 2);
}

#[tokio::test]
#[ignore]
async fn nodes_without_summaries_and_same_call_nodes_never_warn() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    let (memory, indexer) = live_memory(&e, &engine).await;
    remember(
        &memory,
        json!({"entities": [{"type": "Place", "name": "Madrid"}]}),
    )
    .await;
    run_pass(&indexer).await;
    let lisbon = remember(
        &memory,
        json!({"entities": [{"type": "Place", "name": "Lisbon"}]}),
    )
    .await;
    assert!(lisbon.possible_duplicates.is_empty());
    let pair = remember(
        &memory,
        json!({"entities": [
            {"type": "Theme", "name": "Pottery", "summary": CLAY},
            {"type": "Theme", "name": "Ceramics", "summary": CLAY}
        ]}),
    )
    .await;
    assert!(pair.possible_duplicates.is_empty());
}

#[tokio::test]
#[ignore]
async fn restart_with_persisted_vectors_stays_fts_only_until_the_pass() {
    let Some(engine) = engine() else { return };
    let e = env().await;
    seed_fixture(&e).await;
    let (_, first) = semantic_on(&e, &engine).await;
    run_pass(&first).await;
    let (semantic, indexer) = semantic_on(&e, &engine).await;
    assert!(semantic.vectors().len().0 > 0);
    let svc = RecallService::open(e.storage.clone(), semantic.clone())
        .await
        .unwrap();
    let query = NODE_QUERIES[0].0;
    let before = recall(&svc, query).await;
    assert_eq!(before.semantic, SemanticState::Pending);
    assert!(before.nodes.iter().all(|n| n.name != "Ana Ruiz"));
    run_pass(&indexer).await;
    let after = recall(&svc, query).await;
    assert_eq!(after.semantic, SemanticState::On);
    assert_eq!(after.nodes[0].name, "Ana Ruiz");
}
