use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use clap::Parser;
use clap::error::ErrorKind;
use hippocampus::cli::{self, Cli, CliError};
use hippocampus::schemas::eval::QueryLegs;
use hippocampus::schemas::{CorpusFile, EvalReport};
use hippocampus::services::eval::{ParityBreach, compare_parity};
use hippocampus::services::{EvalError, EvalService};
use hippocampus::storage::Storage;
use hippocampus::storage::sqlite::SqliteStorage;
use tempfile::TempDir;

const AS_OF_2026: i64 = 1_782_864_000_000;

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
  - key: market-day
    remember:
      text: "Bought oranges and bread at the Thursday market near the square."
      occurred_at: 2026-06-20
      lang: en
  - remember:
      entities:
        - {type: Person, name: Marta Quiroga, summary: "Invented neighbour who repaints furniture."}
"#;

const QUERIES: &str = r#"
queries:
  - {id: lex, q: "tell me about la villa", lang: en, category: lexicon, expect_nodes: [Valdemora]}
  - {id: ent, q: "what did Marta Quiroga say", lang: en, category: entity, expect_nodes: [Marta Quiroga]}
  - {id: doc, q: "fishing boats leaving the harbor", lang: en, category: document, expect_docs: [harbor-walk]}
"#;

const NODE_QUERIES: &str = r#"
queries:
  - {id: lex, q: "tell me about la villa", lang: en, category: lexicon, expect_nodes: [Valdemora]}
  - {id: ent, q: "what did Marta Quiroga say", lang: en, category: entity, expect_nodes: [Marta Quiroga]}
"#;

fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
    let mut full = vec!["hippocampus", "eval"];
    full.extend_from_slice(args);
    Cli::try_parse_from(full)
}

fn eval(args: &[&str]) -> Result<(), CliError> {
    cli::run(parse(args).unwrap())
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn write(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path
}

fn model_dir() -> Option<String> {
    let dir = std::env::var("HIPPOCAMPUS_MODEL_DIR").ok();
    if dir.is_none() {
        eprintln!("HIPPOCAMPUS_MODEL_DIR not set, skipping");
    }
    dir
}

#[test]
fn pg_engine_needs_a_corpus_and_fails_before_any_file_is_read() {
    let err = eval(&["--queries", "/nonexistent/q.yaml", "--engine", "pg"]).unwrap_err();
    assert!(matches!(err, CliError::Eval(EvalError::PgNeedsCorpus)));
}

#[test]
fn corpus_and_db_conflict_and_bad_engine_are_usage_errors() {
    let e = parse(&["--queries", "q", "--corpus", "c", "--db", "d"]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::ArgumentConflict);
    let e = parse(&["--queries", "q", "--engine", "mysql"]).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::InvalidValue);
}

#[test]
fn missing_model_is_refused() {
    let dir = TempDir::new().unwrap();
    let q = write(dir.path(), "q.yaml", QUERIES);
    let c = write(dir.path(), "c.yaml", CORPUS);
    let m = dir.path().join("no-model");
    let err = eval(&["--queries", s(&q), "--corpus", s(&c), "--model-dir", s(&m)]).unwrap_err();
    assert!(matches!(err, CliError::Model(_)));
}

#[test]
fn real_data_inside_a_repository_is_refused_but_the_fixture_run_is_not() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let q = write(&work, "q.yaml", QUERIES);
    let c = write(&work, "c.yaml", CORPUS);
    let m = dir.path().join("no-model");
    let db = dir.path().join("h.db");
    let err = eval(&["--queries", s(&q), "--db", s(&db), "--model-dir", s(&m)]).unwrap_err();
    assert!(matches!(err, CliError::Eval(EvalError::InsideRepository)));
    let err = eval(&["--queries", s(&q), "--corpus", s(&c), "--model-dir", s(&m)]).unwrap_err();
    assert!(matches!(err, CliError::Model(_)));
}

#[test]
fn a_version_1_baseline_is_refused_before_the_model_loads() {
    let dir = TempDir::new().unwrap();
    let q = write(dir.path(), "q.yaml", QUERIES);
    let c = write(dir.path(), "c.yaml", CORPUS);
    write(dir.path(), "q.baseline.json", r#"{"v":1}"#);
    let m = dir.path().join("no-model");
    let err = eval(&["--queries", s(&q), "--corpus", s(&c), "--model-dir", s(&m)]).unwrap_err();
    assert!(matches!(err, CliError::Eval(EvalError::BaselineVersion(1))));
}

#[test]
fn invalid_queries_are_rejected_without_echoing_content() {
    let dir = TempDir::new().unwrap();
    let q = write(
        dir.path(),
        "q.yaml",
        "queries:\n  - {id: a, q: secret words, lang: en}\n",
    );
    let err = eval(&["--queries", s(&q), "--corpus", s(&q)]).unwrap_err();
    let text = err.to_string();
    assert!(
        matches!(err, CliError::Eval(EvalError::Parse { .. })),
        "{text}"
    );
    assert!(!text.contains("secret"));
}

fn read_report(path: &Path) -> EvalReport {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn edit_baseline(path: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    edit(&mut v);
    std::fs::write(path, serde_json::to_vec(&v).unwrap()).unwrap();
}

fn binary(args: &[&str]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hippocampus"))
        .arg("eval")
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
#[ignore = "needs HIPPOCAMPUS_MODEL_DIR"]
fn corpus_baseline_lifecycle() {
    let Some(model) = model_dir() else { return };
    let dir = TempDir::new().unwrap();
    let q = write(dir.path(), "q.yaml", QUERIES);
    let c = write(dir.path(), "c.yaml", CORPUS);
    let baseline = dir.path().join("q.baseline.json");
    let json = dir.path().join("out.json");
    let args = ["--queries", s(&q), "--corpus", s(&c), "--model-dir", &model];

    eval(&args).unwrap();
    let first = read_report(&baseline);
    assert_eq!(first.as_of_ms, AS_OF_2026);
    assert_eq!(first.v, 2);
    assert!(first.overall.output.is_some());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&baseline).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    let (code, out) = binary(&args);
    assert_eq!(code, Some(0));
    assert!(out.contains("0 regressions"), "{out}");

    let original = std::fs::read(&baseline).unwrap();
    edit_baseline(&baseline, |v| {
        let r = v["overall"]["node_r10"].as_f64().unwrap();
        v["overall"]["node_r10"] = (r + 0.05).into();
    });
    assert!(matches!(eval(&args), Err(CliError::Regressed(1))));
    assert_eq!(binary(&args).0, Some(3));

    std::fs::write(&baseline, &original).unwrap();
    edit_baseline(&baseline, |v| v["queries_sha256"] = "00".into());
    assert!(matches!(
        eval(&args),
        Err(CliError::Eval(EvalError::BaselineMismatch {
            field: "queries_sha256"
        }))
    ));
    assert_eq!(binary(&args).0, Some(1));

    let mut record = args.to_vec();
    record.extend(["--record", "--json", s(&json)]);
    eval(&record).unwrap();
    assert_eq!(read_report(&baseline).queries_sha256, first.queries_sha256);
    let raw = std::fs::read_to_string(&json).unwrap();
    assert_eq!(read_report(&json), read_report(&baseline));
    for secret in ["la villa", "Marta", "Valdemora", "harbor", "fishing"] {
        assert!(!raw.contains(secret), "{secret}");
    }
}

#[test]
#[ignore = "needs HIPPOCAMPUS_MODEL_DIR"]
fn db_snapshot_run_works_while_the_database_is_held_open() {
    let Some(model) = model_dir() else { return };
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("h.db");
    let rt = tokio::runtime::Runtime::new().unwrap();
    let live = rt.block_on(async {
        let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&db).await.unwrap());
        let corpus = CorpusFile::parse(CORPUS.as_bytes()).unwrap();
        EvalService::seed(&storage, corpus).await.unwrap();
        storage
    });
    let q = write(dir.path(), "real.yaml", NODE_QUERIES);
    eval(&["--queries", s(&q), "--db", s(&db), "--model-dir", &model]).unwrap();
    let report = read_report(&dir.path().join("real.baseline.json"));
    assert_eq!(report.counts.queries, 2);
    assert_eq!(report.counts.documents, 2);
    drop(live);
}

fn fake_report(node: Option<f64>, doc: Option<f64>) -> EvalReport {
    serde_json::from_value(serde_json::json!({
        "v": 1, "engine": "sqlite", "queries_sha256": "q", "corpus_sha256": "c",
        "index_version": "i", "as_of_ms": 1,
        "counts": {"nodes": 1, "documents": 1, "queries": 2},
        "overall": {"queries": 2, "node_r10": node, "doc_r10": doc, "node_mrr": node, "doc_mrr": doc},
        "by_category": {}, "by_lang": {}, "queries": []
    }))
    .unwrap()
}

fn ids(prefix: &str, n: usize) -> Vec<String> {
    (0..n).map(|i| format!("{prefix}{i}")).collect()
}

fn legs(id: &str) -> QueryLegs {
    QueryLegs {
        id: id.into(),
        vector_nodes: ids("vn", 10),
        vector_docs: ids("vd", 10),
        fts_nodes: ids("fn", 10),
        fts_docs: ids("fd", 10),
    }
}

fn breaches(pg_report: &EvalReport, edit: impl FnOnce(&mut Vec<QueryLegs>)) -> Vec<ParityBreach> {
    let base = vec![legs("a"), legs("b")];
    let mut cur = base.clone();
    edit(&mut cur);
    match compare_parity(
        (&fake_report(Some(0.9), Some(0.8)), &base),
        (pg_report, &cur),
    ) {
        Err(EvalError::Parity(p)) => p.0,
        other => panic!("expected a parity breach, got {other:?}"),
    }
}

#[test]
fn eval_compare_passes_within_thresholds() {
    let base = vec![legs("a"), legs("b")];
    let mut cur = base.clone();
    cur[0].fts_nodes[9] = "other".into();
    cur[1].fts_docs[8] = "other".into();
    let pg = fake_report(Some(0.92), Some(0.78));
    let n = compare_parity((&fake_report(Some(0.9), Some(0.8)), &base), (&pg, &cur)).unwrap();
    assert!((n.fts_overlap - 0.95).abs() < 1e-9, "{}", n.fts_overlap);
    assert!((n.node_delta - 0.02).abs() < 1e-9);
    assert!((n.doc_delta - 0.02).abs() < 1e-9);
}

#[test]
fn eval_compare_breach_exits_3() {
    let pg = fake_report(Some(0.9), Some(0.8));
    let vector = breaches(&pg, |l| l[1].vector_docs.swap(0, 1));
    assert_eq!(
        vector,
        [ParityBreach::VectorLeg {
            query: "b".into(),
            leg: "docs"
        }]
    );

    let overlap = breaches(&pg, |l| {
        l[0].fts_nodes = ids("x", 10);
        l[1].fts_docs = ids("x", 10);
    });
    assert!(matches!(
        overlap[..],
        [ParityBreach::FtsOverlap { measured, .. }] if (measured - 0.5).abs() < 1e-9
    ));

    let fused = breaches(&fake_report(Some(0.9 - 0.04), None), |_| {});
    assert_eq!(fused.len(), 2);
    assert!(matches!(
        fused[0],
        ParityBreach::FusedDelta {
            metric: "node R@10",
            ..
        }
    ));
    assert!(matches!(
        fused[1],
        ParityBreach::FusedDelta {
            metric: "doc R@10",
            pg: None,
            ..
        }
    ));
    let text = EvalError::Parity(hippocampus::services::eval::ParityError(fused)).to_string();
    assert!(
        text.contains("node R@10") && text.contains("0.860"),
        "{text}"
    );
}

#[test]
fn eval_compare_refuses_mismatched_or_legless_reports() {
    let r = fake_report(Some(0.9), Some(0.8));
    let mut other = r.clone();
    other.queries_sha256 = "z".into();
    let l = vec![legs("a")];
    assert!(matches!(
        compare_parity((&r, &l), (&other, &l)),
        Err(EvalError::BaselineMismatch {
            field: "queries_sha256"
        })
    ));
    assert!(matches!(
        compare_parity((&r, &[]), (&r, &l)),
        Err(EvalError::LegsMissing)
    ));
}

fn pg_url() -> Option<String> {
    let url = std::env::var("HIPPOCAMPUS_TEST_PG_URL").ok();
    if url.is_none() {
        eprintln!("skipped: no PG");
    }
    url
}

fn leftover_eval_schemas(url: &str) -> Vec<String> {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let pool = sqlx::PgPool::connect(url).await.unwrap();
        let names = sqlx::query_scalar(
            "SELECT nspname FROM pg_namespace WHERE nspname LIKE 'eval\\_%' ORDER BY 1",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        pool.close().await;
        names
    })
}

#[test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL and HIPPOCAMPUS_MODEL_DIR"]
fn eval_pg_runs() {
    let (Some(url), Some(model)) = (pg_url(), model_dir()) else {
        return;
    };
    let dir = TempDir::new().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/eval");
    let (q, c) = (fixtures.join("queries.yaml"), fixtures.join("corpus.yaml"));
    let sqlite_json = dir.path().join("sqlite.json");
    let base = dir.path().join("base.json");
    eval(&[
        "--queries",
        s(&q),
        "--corpus",
        s(&c),
        "--model-dir",
        &model,
        "--baseline",
        s(&base),
        "--record",
        "--json",
        s(&sqlite_json),
    ])
    .unwrap();

    let pg_json = dir.path().join("pg.json");
    let pg = [
        "--queries",
        s(&q),
        "--corpus",
        s(&c),
        "--model-dir",
        &model,
        "--engine",
        "pg",
        "--database-url",
        &url,
        "--compare",
        s(&sqlite_json),
        "--json",
        s(&pg_json),
    ];
    eval(&pg).unwrap();
    assert_eq!(
        read_report(&pg_json).engine,
        hippocampus::schemas::EvalEngine::Pg
    );
    assert!(leftover_eval_schemas(&url).is_empty());
    let raw = std::fs::read_to_string(&pg_json).unwrap();
    assert!(!raw.contains(&url) && !raw.contains("postgres://"));

    let mut tampered: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&sqlite_json).unwrap()).unwrap();
    let legs = tampered["legs"][0]["vector_nodes"].as_array_mut().unwrap();
    legs.swap(0, 1);
    std::fs::write(&sqlite_json, serde_json::to_vec(&tampered).unwrap()).unwrap();
    assert!(matches!(
        eval(&pg),
        Err(CliError::Eval(EvalError::Parity(_)))
    ));
    assert_eq!(binary(&pg).0, Some(3));
    assert!(leftover_eval_schemas(&url).is_empty());
}
