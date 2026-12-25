use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use hippocampus::recall::score::Params;
use hippocampus::schemas::{
    CorpusFile, EvalCategory, EvalFile, EvalQuery, QueryResult, ReviewFile, ReviewStatus,
    TargetFile,
};
use hippocampus::services::{Corpus, EvalService, TuneError, TuneService};
use hippocampus::storage::Storage;
use hippocampus::storage::sqlite::SqliteStorage;
use tempfile::TempDir;

const DATE: &str = "2026-12-09";
const CLEAN: &str = "xylophone orchestra rehearsal";

fn entity(kind: &str, name: &str, alias: &str, hub: bool) -> String {
    let mut out = format!(
        "  - remember:\n      entities:\n        - {{type: {kind}, name: {name}, aliases: [{alias}], summary: \"Invented note about gardening of lupine beds.\"}}\n"
    );
    if hub {
        out.push_str("        - {type: Theme, name: Hubby}\n      links:\n");
        out.push_str(&format!(
            "        - {{from: Hubby, type: related_to, to: {name}}}\n"
        ));
    }
    out
}

fn doc(i: usize, lang: &str) -> String {
    let filler = "plain filler sentence about nothing. ".repeat(20);
    format!(
        "  - key: doc{i}\n    remember:\n      text: \"Entry {i} {filler}marmalade\"\n      lang: {lang}\n      occurred_at: 2025-{:02}-10\n      entities:\n        - {{type: Theme, name: Tema{:02}}}\n",
        i % 12 + 1,
        i % 26
    )
}

fn corpus_yaml() -> String {
    let mut out = String::from("as_of: 2026-07-01\nentries:\n");
    out.push_str(&entity("Theme", "Hubby", "hubalias", false));
    out.push_str(&entity("Self", "Yo", "yoalias", false));
    for i in 0..12 {
        out.push_str(&entity(
            "Term",
            &format!("Termo{i:02}"),
            &format!("jerga{i:02}"),
            true,
        ));
        out.push_str(&entity(
            "Person",
            &format!("Persona{i:02}"),
            &format!("apodo{i:02}"),
            true,
        ));
    }
    for i in 0..26 {
        out.push_str(&entity(
            "Theme",
            &format!("Tema{i:02}"),
            &format!("tematica{i:02}"),
            true,
        ));
    }
    (0..12).for_each(|i| out.push_str(&doc(i, "es")));
    (12..26).for_each(|i| out.push_str(&doc(i, "en")));
    out
}

struct Env {
    dir: TempDir,
    db: std::path::PathBuf,
}

async fn env() -> Env {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("live.db");
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&db).await.unwrap());
    let corpus = CorpusFile::parse(corpus_yaml().as_bytes()).unwrap();
    EvalService::seed(&storage, corpus).await.unwrap();
    storage.close().await;
    Env { dir, db }
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn targets_of(path: &Path) -> TargetFile {
    TargetFile::parse(&std::fs::read(path).unwrap()).unwrap()
}

fn query(id: &str, category: EvalCategory, q: &str, target: &str) -> EvalQuery {
    let (nodes, docs) = match target.strip_prefix("d:") {
        Some(_) => (vec![], vec![target.to_owned()]),
        None => (vec![target.to_owned()], vec![]),
    };
    EvalQuery {
        id: id.to_owned(),
        q: q.to_owned(),
        lang: "en".to_owned(),
        category,
        expect_nodes: nodes,
        expect_docs: docs,
    }
}

fn draft(targets: &TargetFile, text: impl Fn(usize) -> String) -> EvalFile {
    let queries = targets.cards.iter().enumerate();
    let queries = queries.map(|(i, c)| query(&c.card, c.category, &text(i), &c.target));
    EvalFile {
        queries: queries.collect(),
    }
}

fn review_of(draft: &EvalFile, status: ReviewStatus) -> ReviewFile {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("review.yaml");
    TuneService::start_review(draft, &path).unwrap();
    let mut review = ReviewFile::parse(&std::fs::read(&path).unwrap()).unwrap();
    review.rows.iter_mut().for_each(|r| r.status = status);
    review
}

#[tokio::test]
async fn sample_is_deterministic_per_seed() {
    let env = env().await;
    let out = |name: &str| env.dir.path().join("eval").join(name);
    TuneService::sample(&env.db, 7, &out("a.yaml"))
        .await
        .unwrap();
    TuneService::sample(&env.db, 7, &out("b.yaml"))
        .await
        .unwrap();
    TuneService::sample(&env.db, 8, &out("c.yaml"))
        .await
        .unwrap();
    let read = |n: &str| std::fs::read(out(n)).unwrap();
    assert_eq!(read("a.yaml"), read("b.yaml"));
    assert_ne!(read("a.yaml"), read("c.yaml"));
    assert_eq!(targets_of(&out("a.yaml")).seed, 7);
}

#[tokio::test]
async fn sample_fills_quotas_with_resolvable_unique_targets_in_private_files() {
    let env = env().await;
    let out = env.dir.path().join("eval").join("targets.yaml");
    let counts = TuneService::sample(&env.db, 1, &out).await.unwrap();
    assert_eq!(mode(&out), 0o600);
    assert_eq!(mode(out.parent().unwrap()), 0o700);
    let targets = targets_of(&out);
    assert_eq!(targets.cards.len(), 60);
    for category in [
        EvalCategory::Paraphrase,
        EvalCategory::Spanish,
        EvalCategory::Mixed,
        EvalCategory::Lexicon,
        EvalCategory::Entity,
        EvalCategory::Document,
    ] {
        let in_category = targets.cards.iter().filter(|c| c.category == category);
        assert_eq!(in_category.count(), 10, "{category:?}");
        let counted: usize = counts
            .iter()
            .filter(|c| c.category == category)
            .map(|c| c.count)
            .sum();
        assert_eq!(counted, 10);
    }
    let mut seen: Vec<&str> = targets.cards.iter().map(|c| c.target.as_str()).collect();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 60);
    let names: Vec<&str> = targets
        .cards
        .iter()
        .filter_map(|c| c.name.as_deref())
        .collect();
    assert!(!names.contains(&"Hubby") && !names.contains(&"Yo"));
    let corpus = Corpus::load(&env.db).await.unwrap();
    let all = draft(&targets, |_| CLEAN.to_owned());
    assert_eq!(
        TuneService::check(&all, &targets, &corpus).unwrap().len(),
        60
    );
}

#[tokio::test]
async fn sample_balances_strata_inside_a_category() {
    let env = env().await;
    let out = env.dir.path().join("t.yaml");
    let counts = TuneService::sample(&env.db, 3, &out).await.unwrap();
    let paraphrase: Vec<_> = counts
        .iter()
        .filter(|c| c.category == EvalCategory::Paraphrase)
        .collect();
    assert!(
        paraphrase.len() >= 3,
        "degree terciles spread the node targets"
    );
    let mixed: Vec<_> = counts
        .iter()
        .filter(|c| c.category == EvalCategory::Mixed)
        .collect();
    assert!(mixed.len() >= 3, "age terciles spread the doc targets");
    assert!(mixed.iter().all(|c| c.stratum.starts_with("es/")));
}

struct Sampled {
    env: Env,
    targets: TargetFile,
    corpus: Corpus,
}

async fn sampled() -> Sampled {
    let env = env().await;
    let out = env.dir.path().join("t.yaml");
    TuneService::sample(&env.db, 5, &out).await.unwrap();
    let targets = targets_of(&out);
    let corpus = Corpus::load(&env.db).await.unwrap();
    Sampled {
        env,
        targets,
        corpus,
    }
}

fn first_of(s: &Sampled, category: EvalCategory) -> usize {
    s.targets
        .cards
        .iter()
        .position(|c| c.category == category)
        .unwrap()
}

#[tokio::test]
async fn check_flags_shared_content_words_and_exempts_lexicon_and_entity() {
    let s = sampled().await;
    let dirty = ["lupine", "marmalade"];
    let text = |i: usize| match s.targets.cards[i].category {
        EvalCategory::Document => dirty[1].to_owned(),
        EvalCategory::Paraphrase | EvalCategory::Lexicon | EvalCategory::Entity => {
            dirty[0].to_owned()
        }
        _ => CLEAN.to_owned(),
    };
    let file = draft(&s.targets, text);
    let overlaps = TuneService::check(&file, &s.targets, &s.corpus).unwrap();
    for o in &overlaps {
        let flagged = matches!(
            o.category,
            EvalCategory::Paraphrase | EvalCategory::Document
        );
        assert_eq!(o.violation(), flagged, "{}", o.id);
        assert_eq!(
            o.shared > 0,
            flagged || matches!(o.category, EvalCategory::Lexicon | EvalCategory::Entity)
        );
    }
    let shown = format!("{overlaps:?}");
    assert!(dirty.iter().all(|w| !shown.contains(w)));
    let clean = draft(&s.targets, |_| CLEAN.to_owned());
    let none = TuneService::check(&clean, &s.targets, &s.corpus).unwrap();
    assert!(none.iter().all(|o| o.shared == 0));
}

#[tokio::test]
async fn check_rejects_a_query_without_a_matching_card() {
    let s = sampled().await;
    let mut file = draft(&s.targets, |_| CLEAN.to_owned());
    file.queries[0].id = "zz99".to_owned();
    let err = TuneService::check(&file, &s.targets, &s.corpus).unwrap_err();
    assert!(matches!(err, TuneError::Unmatched(id) if id == "zz99"));
}

#[tokio::test]
async fn start_review_writes_pending_rows_and_never_overwrites() {
    let s = sampled().await;
    let file = draft(&s.targets, |_| CLEAN.to_owned());
    let path = s.env.dir.path().join("review.yaml");
    TuneService::start_review(&file, &path).unwrap();
    assert_eq!(mode(&path), 0o600);
    let review = ReviewFile::parse(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(review.rows.len(), 60);
    assert!(
        review
            .rows
            .iter()
            .all(|r| r.status == ReviewStatus::Pending)
    );
    assert!(TuneService::start_review(&file, &path).is_err());
}

fn finalize(
    s: &Sampled,
    file: &EvalFile,
    review: &ReviewFile,
) -> Result<hippocampus::services::tune::FinalizeSummary, TuneError> {
    let dir = s.env.dir.path().join("out");
    TuneService::finalize(
        file,
        review,
        &s.targets,
        &s.corpus,
        &dir.join("queries.yaml"),
        &dir.join("review.log"),
        DATE,
    )
}

#[tokio::test]
async fn finalize_refuses_pending_rows() {
    let s = sampled().await;
    let file = draft(&s.targets, |_| CLEAN.to_owned());
    let mut review = review_of(&file, ReviewStatus::Ok);
    review.rows[3].status = ReviewStatus::Pending;
    assert!(matches!(
        finalize(&s, &file, &review),
        Err(TuneError::Pending(1))
    ));
    assert!(!s.env.dir.path().join("out").exists());
}

#[tokio::test]
async fn finalize_refuses_an_enforced_overlap_but_ignores_rejected_rows() {
    let s = sampled().await;
    let bad = first_of(&s, EvalCategory::Paraphrase);
    let file = draft(&s.targets, |i| {
        if i == bad {
            "lupine".into()
        } else {
            CLEAN.into()
        }
    });
    let mut review = review_of(&file, ReviewStatus::Ok);
    let id = file.queries[bad].id.clone();
    match finalize(&s, &file, &review) {
        Err(TuneError::Overlap(ids)) => assert_eq!(ids, vec![id]),
        other => panic!("expected overlap, got {other:?}"),
    }
    review.rows[bad].status = ReviewStatus::Rejected;
    assert_eq!(finalize(&s, &file, &review).unwrap().kept, 59);
}

#[tokio::test]
async fn finalize_writes_private_queries_and_a_counts_only_log() {
    let s = sampled().await;
    let file = draft(&s.targets, |i| format!("{CLEAN} variant{i}"));
    let mut review = review_of(&file, ReviewStatus::Ok);
    let rejected = first_of(&s, EvalCategory::Lexicon);
    let edited = first_of(&s, EvalCategory::Paraphrase);
    review.rows[rejected].status = ReviewStatus::Rejected;
    review.rows[edited].status = ReviewStatus::Edited;
    finalize(&s, &file, &review).unwrap();
    finalize(&s, &file, &review).unwrap();
    let dir = s.env.dir.path().join("out");
    assert_eq!(mode(&dir.join("queries.yaml")), 0o600);
    assert_eq!(mode(&dir.join("review.log")), 0o600);
    let kept = EvalFile::parse(&std::fs::read(dir.join("queries.yaml")).unwrap()).unwrap();
    assert_eq!(kept.queries.len(), 59);
    assert!(
        kept.queries
            .iter()
            .all(|q| q.id != file.queries[rejected].id)
    );
    let log = std::fs::read_to_string(dir.join("review.log")).unwrap();
    let line = "2026-12-09 reviewed=60 ok=58 edited=1 rejected=1 kept=59 per_category=p:10,s:10,m:10,l:9,e:10,d:10\n";
    assert_eq!(log, format!("{line}{line}"));
    assert!(file.queries.iter().all(|q| !log.contains(&q.q)));
    assert!(!log.contains("xylophone"));
}

const MINI_CORPUS: &str = r#"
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

const MINI_QUERIES: [(&str, EvalCategory, &str, &str); 6] = [
    (
        "lex",
        EvalCategory::Lexicon,
        "tell me about la villa",
        "Valdemora",
    ),
    (
        "ent",
        EvalCategory::Entity,
        "what did Marta Quiroga say",
        "Marta Quiroga",
    ),
    (
        "doc",
        EvalCategory::Document,
        "fishing boats leaving the harbor",
        "d:harbor-walk",
    ),
    (
        "mkt",
        EvalCategory::Document,
        "oranges and bread at the market",
        "d:market-day",
    ),
    (
        "par",
        EvalCategory::Paraphrase,
        "the neighbour who repaints furniture",
        "Marta Quiroga",
    ),
    (
        "mix",
        EvalCategory::Mixed,
        "coastal town small",
        "Valdemora",
    ),
];

fn mini_file() -> EvalFile {
    let queries = MINI_QUERIES.iter().map(|(id, category, q, target)| {
        let mut query = query(id, *category, q, "n:x");
        let (nodes, docs) = match target.strip_prefix("d:") {
            Some(key) => (vec![], vec![key.to_owned()]),
            None => (vec![(*target).to_owned()], vec![]),
        };
        (query.expect_nodes, query.expect_docs) = (nodes, docs);
        query
    });
    EvalFile {
        queries: queries.collect(),
    }
}

async fn mini_service(
    engine: Option<Arc<hippocampus::recall::EmbeddingEngine>>,
    corpus: &str,
) -> (TempDir, EvalService, hippocampus::services::DocKeys) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("eval.db");
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&path).await.unwrap());
    let keys = EvalService::seed(&storage, CorpusFile::parse(corpus.as_bytes()).unwrap())
        .await
        .unwrap();
    (dir, EvalService::open(storage, engine).await.unwrap(), keys)
}

const AS_OF: i64 = 1_782_864_000_000;

type RankRow<'a> = (&'a str, &'a [Option<u32>], &'a [Option<u32>]);

fn rank_rows(results: &[QueryResult]) -> Vec<RankRow<'_>> {
    results
        .iter()
        .map(|r| (r.id.as_str(), &r.node_ranks[..], &r.doc_ranks[..]))
        .collect()
}

#[tokio::test]
async fn ranks_at_default_params_equal_the_eval_run_without_a_model() {
    let (_dir, service, keys) = mini_service(None, MINI_CORPUS).await;
    let file = mini_file();
    let run = service.run(&file, &keys, AS_OF).await.unwrap();
    let cases = TuneService::prepare(&service, &file, &keys, AS_OF)
        .await
        .unwrap();
    let ranked = TuneService::ranks(&cases, &Params::DEFAULT);
    assert_eq!(ranked.len(), file.queries.len());
    assert_eq!(rank_rows(&ranked), rank_rows(&run.results));
}

#[tokio::test]
async fn prepare_and_sweep_refuse_invalid_input() {
    let (_dir, service, keys) = mini_service(None, MINI_CORPUS).await;
    let mut file = mini_file();
    file.queries[1].id = file.queries[0].id.clone();
    let err = TuneService::prepare(&service, &file, &keys, AS_OF).await;
    assert!(matches!(err, Err(TuneError::Eval(_))));
    assert!(matches!(
        TuneService::sweep(&[], 7, AS_OF),
        Err(TuneError::NoQueries)
    ));
}

#[tokio::test]
async fn sweep_report_is_private_numbers_only_and_consistent() {
    let (dir, service, keys) = mini_service(None, MINI_CORPUS).await;
    let file = mini_file();
    let cases = TuneService::prepare(&service, &file, &keys, AS_OF)
        .await
        .unwrap();
    let report = TuneService::sweep(&cases, 7, AS_OF).unwrap();
    assert_eq!(report.train_queries + report.holdout_queries, 6);
    assert_eq!(report.accepted, report.failed.is_empty());
    assert_eq!(report.as_of_ms, AS_OF);
    if !report.accepted {
        assert_eq!(report.selected, report.default);
    }
    let out = dir.path().join("sweep");
    assert!(TuneService::write_sweep(&report, &out, "../x").is_err());
    let path = TuneService::write_sweep(&report, &out, DATE).unwrap();
    assert_eq!(path, out.join("sweep-2026-12-09.json"));
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&out), 0o700);
    let raw = std::fs::read_to_string(&path).unwrap();
    for (_, _, q, _) in MINI_QUERIES {
        assert!(!raw.contains(q), "{q}");
    }
    for secret in ["Valdemora", "Marta", "harbor", "market", "coastal"] {
        assert!(!raw.contains(secret), "{secret}");
    }
    let back: hippocampus::schemas::SweepReport = serde_json::from_str(&raw).unwrap();
    assert_eq!(back, report);
}

fn fixture(name: &str) -> Vec<u8> {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    std::fs::read(root.join("tests/fixtures/eval").join(name)).unwrap()
}

fn engine() -> Option<Arc<hippocampus::recall::EmbeddingEngine>> {
    use hippocampus::recall::{EmbeddingEngine, ModelManager};
    let Ok(dir) = std::env::var("HIPPOCAMPUS_MODEL_DIR") else {
        eprintln!("HIPPOCAMPUS_MODEL_DIR not set, skipping");
        return None;
    };
    let paths = ModelManager::new(dir).verify().unwrap();
    Some(Arc::new(EmbeddingEngine::load(&paths).unwrap()))
}

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_MODEL_DIR"]
async fn fixture_ranks_equal_the_eval_run_and_a_sweep_completes() {
    let Some(engine) = engine() else { return };
    let corpus_bytes = fixture("corpus.yaml");
    let as_of = CorpusFile::parse(&corpus_bytes)
        .unwrap()
        .as_of_ms()
        .unwrap();
    let (dir, service, keys) =
        mini_service(Some(engine), std::str::from_utf8(&corpus_bytes).unwrap()).await;
    let file = EvalFile::parse(&fixture("queries.yaml")).unwrap();
    let run = service.run(&file, &keys, as_of).await.unwrap();
    let cases = TuneService::prepare(&service, &file, &keys, as_of)
        .await
        .unwrap();
    let ranked = TuneService::ranks(&cases, &Params::DEFAULT);
    assert_eq!(ranked.len(), 48);
    for (got, want) in ranked.iter().zip(&run.results) {
        assert_eq!(
            rank_rows(std::slice::from_ref(got)),
            rank_rows(std::slice::from_ref(want)),
            "{}",
            want.id
        );
    }

    let report = TuneService::sweep(&cases, 7, as_of).unwrap();
    assert_eq!(report.train_queries + report.holdout_queries, 48);
    assert_eq!(report.accepted, report.failed.is_empty());
    assert_eq!(report.overall.before.queries, 48);
    if report.accepted {
        assert_ne!(report.selected, report.default);
    } else {
        assert_eq!(report.selected, report.default);
        assert_eq!(report.overall.after, report.overall.before);
    }
    let path = TuneService::write_sweep(&report, &dir.path().join("sweep"), DATE).unwrap();
    assert_eq!(mode(&path), 0o600);
}

const LINKED_CORPUS: &str = r#"
as_of: 2026-07-01
entries:
  - remember:
      entities:
        - {type: Place, name: Valdemora, aliases: [la villa], summary: "Small invented coastal town."}
        - {type: Person, name: Marta Quiroga, summary: "Invented neighbour who repaints furniture."}
      links:
        - {from: Marta Quiroga, type: related_to, to: Valdemora}
"#;

#[tokio::test]
async fn ranks_honour_the_given_params() {
    let (_dir, service, keys) = mini_service(None, LINKED_CORPUS).await;
    let mut file = mini_file();
    file.queries.truncate(1);
    file.queries[0].expect_nodes = vec!["Marta Quiroga".to_owned()];
    let cases = TuneService::prepare(&service, &file, &keys, AS_OF)
        .await
        .unwrap();
    let base = TuneService::ranks(&cases, &Params::DEFAULT);
    assert_eq!(base[0].node_ranks, [Some(2)]);
    let run = service.run(&file, &keys, AS_OF).await.unwrap();
    assert_eq!(rank_rows(&base), rank_rows(&run.results));
    for p in [
        Params {
            w_graph: 0.0,
            ..Params::DEFAULT
        },
        Params {
            hop_decay: 0.0,
            ..Params::DEFAULT
        },
        Params {
            floor: 1.0,
            ..Params::DEFAULT
        },
    ] {
        assert_ne!(TuneService::ranks(&cases, &p), base, "{p:?}");
    }
}
