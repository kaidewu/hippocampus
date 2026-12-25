use std::sync::Arc;

use hippocampus::schemas::{CorpusFile, EvalEngine, EvalFile, RecallInput, SemanticState};
use hippocampus::services::{
    DocKeys, EvalError, EvalMeta, EvalRun, EvalService, RecallService, SemanticService,
    check_identity,
};
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{Storage, StorageError};
use tempfile::TempDir;

const AS_OF_2026: i64 = 1_782_864_000_000;
const AS_OF_2028: i64 = AS_OF_2026 + 731 * 86_400_000;

const CORPUS: &str = r#"
as_of: 2026-07-01
entries:
  - remember:
      entities:
        - {type: Place, name: Valdemora, aliases: [la villa], summary: "Small invented coastal town."}
  - key: harbor-walk
    remember:
      text: "Walked along the quiet harbor at dawn and watched the fishing boats leave."
      occurred_at: 2026-06-10
      lang: en
      entities:
        - {type: Theme, name: Harbor, summary: "The fishing harbor of the town."}
  - key: kiln-night
    remember:
      text: "Fired the new bowls in the kiln and waited for the glaze to settle."
      occurred_at: 2026-05-02
      lang: en
      entities:
        - {type: Theme, name: Pottery, aliases: [ceramica], summary: "Shaping and glazing clay bowls."}
  - remember:
      entities:
        - {type: Person, name: Marta Quiroga, summary: "Invented neighbour who repaints furniture."}
  - key: market-day
    remember:
      text: "Bought oranges and bread at the Thursday market near the square."
      occurred_at: 2026-06-20
      lang: en
  - remember:
      entities:
        - {type: Theme, name: Weather, summary: "Notes about wind and rain."}
"#;

struct Env {
    storage: Arc<dyn Storage>,
    keys: DocKeys,
    _dir: TempDir,
}

async fn open_storage(dir: &TempDir) -> Arc<dyn Storage> {
    Arc::new(
        SqliteStorage::open(&dir.path().join("eval.db"))
            .await
            .unwrap(),
    )
}

async fn seeded(corpus: &str) -> Result<Env, EvalError> {
    let dir = TempDir::new().unwrap();
    let storage = open_storage(&dir).await;
    let corpus = CorpusFile::parse(corpus.as_bytes()).unwrap();
    let keys = EvalService::seed(&storage, corpus).await?;
    Ok(Env {
        storage,
        keys,
        _dir: dir,
    })
}

fn queries(yaml: &str) -> EvalFile {
    EvalFile::parse(yaml.as_bytes()).unwrap()
}

fn meta() -> EvalMeta {
    EvalMeta {
        engine: EvalEngine::Sqlite,
        queries_sha256: "q".into(),
        corpus_sha256: Some("c".into()),
    }
}

async fn run_at(env: &Env, yaml: &str, as_of_ms: i64) -> Result<EvalRun, EvalError> {
    let service = EvalService::open(env.storage.clone(), None).await?;
    service.run(&queries(yaml), &env.keys, as_of_ms).await
}

async fn run_err(corpus: &str, yaml: &str) -> EvalError {
    let env = seeded(corpus).await.unwrap();
    run_at(&env, yaml, AS_OF_2026).await.unwrap_err()
}

fn one_query(expect: &str) -> String {
    format!("queries:\n  - {{id: q1, q: \"harbor\", lang: en, category: entity, {expect}}}\n")
}

#[tokio::test]
async fn seeded_corpus_ranks_pinned_targets_first_and_maps_keys() {
    let env = seeded(CORPUS).await.unwrap();
    let yaml = r#"
queries:
  - {id: lex, q: "tell me about la villa", lang: en, category: lexicon, expect_nodes: [Valdemora]}
  - {id: ent, q: "what did Marta Quiroga say", lang: en, category: entity, expect_nodes: [Marta Quiroga]}
  - {id: doc, q: "fishing boats leaving the harbor", lang: en, category: document, expect_docs: [harbor-walk, market-day]}
"#;
    let service = EvalService::open(env.storage.clone(), None).await.unwrap();
    let run = service
        .run(&queries(yaml), &env.keys, AS_OF_2026)
        .await
        .unwrap();
    assert_eq!(run.results[0].node_ranks, [Some(1)]);
    assert_eq!(run.results[1].node_ranks, [Some(1)]);
    assert_eq!(run.results[2].doc_ranks[0], Some(1));
    assert_eq!(run.semantic, SemanticState::Off);

    let id = env.keys["harbor-walk"];
    let row = env.storage.document(id).await.unwrap().unwrap();
    assert!(row.text.contains("fishing boats"));
    let other = env.storage.document(env.keys["kiln-night"]).await.unwrap();
    assert!(other.unwrap().text.contains("kiln"));

    let snapshot = env.storage.recall_snapshot().await.unwrap();
    let report = service.report(run, meta());
    assert_eq!(report.counts.nodes as usize, snapshot.nodes.len());
    assert_eq!(report.counts.documents, 3);
    assert_eq!(report.counts.queries, 3);
    assert_eq!(report.as_of_ms, AS_OF_2026);
    assert_eq!(report.overall.queries, 3);
}

async fn expect_err(yaml_expect: &str) -> EvalError {
    run_err(CORPUS, &one_query(yaml_expect)).await
}

fn assert_expectation(e: &EvalError, field: &str, index: usize, what: &str) {
    match e {
        EvalError::Expectation {
            id,
            field: f,
            index: i,
            what: w,
        } => assert_eq!((id.as_str(), *f, *i, *w), ("q1", field, index, what)),
        other => panic!("expected Expectation, got {other:?}"),
    }
}

#[tokio::test]
async fn unknown_expectations_name_id_field_index_but_never_the_value() {
    let e = expect_err("expect_nodes: [Pottery, Zebrafish]").await;
    assert_expectation(&e, "expect_nodes", 1, "unknown");
    assert!(!e.to_string().contains("Zebrafish"));

    let e = expect_err("expect_nodes: [\"n:zzzzzz\"]").await;
    assert_expectation(&e, "expect_nodes", 0, "unknown");
    assert!(!e.to_string().contains("zzzzzz"));

    let e = expect_err("expect_docs: [harbor-walk, \"d:zzzzzz\"]").await;
    assert_expectation(&e, "expect_docs", 1, "unknown");

    let e = expect_err("expect_docs: [no-such-key]").await;
    assert_expectation(&e, "expect_docs", 0, "unknown");
    assert!(!e.to_string().contains("no-such-key"));
}

#[tokio::test]
async fn document_key_without_corpus_needs_corpus() {
    let dir = TempDir::new().unwrap();
    let storage = open_storage(&dir).await;
    let service = EvalService::open(storage, None).await.unwrap();
    let file = queries(&one_query("expect_docs: [harbor-walk]"));
    let e = service
        .run(&file, &DocKeys::new(), AS_OF_2026)
        .await
        .unwrap_err();
    assert_expectation(&e, "expect_docs", 0, "needs --corpus");
    assert!(!e.to_string().contains("harbor-walk"));
}

#[tokio::test]
async fn same_name_on_two_node_types_is_ambiguous() {
    let corpus = r#"
as_of: 2026-07-01
entries:
  - remember:
      entities:
        - {type: Theme, name: Mercury, summary: "A theme about the planet."}
        - {type: Place, name: Mercury, summary: "An invented hamlet."}
"#;
    let e = run_err(corpus, &one_query("expect_nodes: [mercury]")).await;
    assert_expectation(&e, "expect_nodes", 0, "ambiguous");
}

#[tokio::test]
async fn invalid_query_file_is_rejected_before_resolution() {
    let env = seeded(CORPUS).await.unwrap();
    let yaml =
        "queries:\n  - {id: bad id, q: x, lang: en, category: entity, expect_nodes: [Pottery]}\n";
    match run_at(&env, yaml, AS_OF_2026).await.unwrap_err() {
        EvalError::Query { id, what } => {
            assert_eq!((id.as_str(), what.as_str()), ("bad id", "invalid id"))
        }
        other => panic!("expected Query, got {other:?}"),
    }
}

fn corpus_issue(e: EvalError) -> (usize, String) {
    match e {
        EvalError::Corpus { entry, what } => (entry, what),
        other => panic!("expected Corpus, got {other:?}"),
    }
}

async fn seed_err(corpus: &str) -> EvalError {
    match seeded(corpus).await {
        Err(e) => e,
        Ok(_) => panic!("seed should fail"),
    }
}

#[tokio::test]
async fn seeding_reports_rejected_entry_and_duplicate_document() {
    let bad_type = r#"
as_of: 2026-07-01
entries:
  - remember:
      entities: [{type: Theme, name: Fine, summary: "A fine theme."}]
  - remember:
      entities: [{type: Nonsense, name: Broken, summary: "Bad type."}]
"#;
    let (entry, what) = corpus_issue(seed_err(bad_type).await);
    assert_eq!(entry, 2);
    assert!(what.starts_with("rejected: entities[0]"), "{what}");

    let twice = r#"
as_of: 2026-07-01
entries:
  - key: first
    remember: {text: "Same words twice.", occurred_at: 2026-06-01, lang: en}
  - key: second
    remember: {text: "Same words twice.", occurred_at: 2026-06-01, lang: en}
"#;
    let (entry, what) = corpus_issue(seed_err(twice).await);
    assert_eq!((entry, what.as_str()), (2, "duplicate document"));

    let no_key =
        "as_of: 2026-07-01\nentries:\n  - remember: {text: \"x\", occurred_at: 2026-06-01}\n";
    let (entry, what) = corpus_issue(seed_err(no_key).await);
    assert_eq!((entry, what.as_str()), (1, "document without key"));
}

const CLOCK_CORPUS: &str = r#"
as_of: 2026-07-01
entries:
  - key: old-strong
    remember:
      text: "Lanterns lit the harbor, and lanterns floated across the harbor."
      occurred_at: 2024-01-05
      lang: en
  - key: recent-weak
    remember:
      text: "Lanterns."
      occurred_at: 2026-01-05
      lang: en
"#;

const CLOCK_QUERY: &str = "queries:\n  - {id: c1, q: \"lanterns harbor\", lang: en, category: document, expect_docs: [old-strong, recent-weak]}\n";

#[tokio::test]
async fn fixed_clock_moves_recency_and_is_repeatable() {
    let env = seeded(CLOCK_CORPUS).await.unwrap();
    let near = run_at(&env, CLOCK_QUERY, AS_OF_2026).await.unwrap();
    let far = run_at(&env, CLOCK_QUERY, AS_OF_2028).await.unwrap();
    assert_eq!(near.results[0].doc_ranks, [Some(2), Some(1)]);
    assert_eq!(far.results[0].doc_ranks, [Some(1), Some(2)]);

    let again = run_at(&env, CLOCK_QUERY, AS_OF_2026).await.unwrap();
    assert_eq!(near.results, again.results);
    let service = EvalService::open(env.storage.clone(), None).await.unwrap();
    assert_eq!(service.report(near, meta()), service.report(again, meta()));
}

#[tokio::test]
async fn recall_at_now_matches_recall() {
    let env = seeded(CORPUS).await.unwrap();
    let recall = RecallService::open(env.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input = || RecallInput {
        query: "harbor boats".to_owned(),
        focus: Vec::new(),
        max_chars: None,
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let at = recall.recall_at(input(), now).await.unwrap();
    assert_eq!(at, recall.recall(input()).await.unwrap());
    assert!(!at.docs.is_empty());
}

fn report_with(patch: impl FnOnce(&mut hippocampus::schemas::EvalReport)) -> Result<(), EvalError> {
    let base = report_for_identity();
    let mut cur = base.clone();
    patch(&mut cur);
    check_identity(&base, &cur)
}

fn report_for_identity() -> hippocampus::schemas::EvalReport {
    let json = serde_json::json!({
        "v": 1, "engine": "sqlite", "queries_sha256": "q", "corpus_sha256": "c",
        "index_version": "i1", "as_of_ms": 0,
        "counts": {"nodes": 0, "documents": 0, "queries": 0},
        "overall": {"queries": 0, "node_r10": null, "doc_r10": null, "node_mrr": null, "doc_mrr": null},
        "by_category": {}, "by_lang": {}, "queries": []
    });
    serde_json::from_value(json).unwrap()
}

#[test]
fn identity_names_the_mismatching_field_and_ignores_index_version() {
    let field = |r: Result<(), EvalError>| match r {
        Err(EvalError::BaselineMismatch { field }) => field,
        other => panic!("expected mismatch, got {other:?}"),
    };
    assert_eq!(field(report_with(|r| r.v = 2)), "v");
    assert_eq!(field(report_with(|r| r.engine = EvalEngine::Pg)), "engine");
    assert_eq!(
        field(report_with(|r| r.queries_sha256 = "x".into())),
        "queries_sha256"
    );
    assert_eq!(
        field(report_with(|r| r.corpus_sha256 = None)),
        "corpus_sha256"
    );
    assert!(report_with(|r| r.index_version = "i2".into()).is_ok());
}

fn size(path: &std::path::Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

#[tokio::test]
async fn snapshot_copies_live_wal_rows_without_touching_the_source() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("live.db");
    let live: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&src).await.unwrap());
    let corpus = CorpusFile::parse(CORPUS.as_bytes()).unwrap();
    EvalService::seed(&live, corpus).await.unwrap();

    let wal = dir.path().join("live.db-wal");
    let lock = dir.path().join("live.db.lock");
    let before = (size(&src), size(&wal), size(&lock));
    assert!(before.1 > 0, "test needs uncheckpointed WAL rows");

    let dst = dir.path().join("copy").join("eval.db");
    let copy = SqliteStorage::snapshot(&src, &dst).await.unwrap();
    let (live_rows, copy_rows) = (
        live.recall_snapshot().await.unwrap(),
        copy.recall_snapshot().await.unwrap(),
    );
    assert_eq!(live_rows.nodes.len(), copy_rows.nodes.len());
    assert_eq!(live_rows.docs.len(), 3);
    assert_eq!(copy_rows.docs.len(), 3);
    assert_eq!(before, (size(&src), size(&wal), size(&lock)));
    assert!(matches!(
        SqliteStorage::open(&src).await.err(),
        Some(StorageError::Locked { .. })
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dst).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[tokio::test]
async fn snapshot_of_a_missing_source_is_not_found() {
    let dir = TempDir::new().unwrap();
    let err = SqliteStorage::snapshot(&dir.path().join("none.db"), &dir.path().join("out.db"))
        .await
        .err();
    match err {
        Some(StorageError::Io { source, .. }) => {
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound)
        }
        other => panic!("expected Io NotFound, got {other:?}"),
    }
}

#[tokio::test]
async fn long_documents_over_the_budget_are_not_visible() {
    let mut corpus = String::from("as_of: 2026-07-01\nentries:\n");
    let mut keys = Vec::new();
    for i in 0..45 {
        let text = format!("lantern entry{i} {}", "quiet ".repeat(1_000));
        corpus.push_str(&format!(
            "  - key: long-{i}\n    remember: {{text: \"{text}\", occurred_at: 2026-06-10, lang: en}}\n"
        ));
        keys.push(format!("long-{i}"));
    }
    let env = seeded(&corpus).await.unwrap();
    let yaml = format!(
        "queries:\n  - {{id: q1, q: \"lantern\", lang: en, category: document, expect_docs: [{}]}}\n",
        keys.join(", ")
    );
    let run = run_at(&env, &yaml, AS_OF_2026).await.unwrap();
    let result = &run.results[0];
    let ranked = result.doc_ranks.iter().flatten().count() as u32;
    let output = result.output.clone().unwrap();
    assert!(output.visible > 0 && output.visible < ranked, "{output:?}");
    assert!(
        output.detail > 0 && output.detail < output.visible,
        "{output:?}"
    );
    assert!(output.chars <= 20_000, "{output:?}");
}
