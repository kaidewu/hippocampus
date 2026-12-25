use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use hippocampus::domain::fold;
use hippocampus::recall::chunk::index_version;
use hippocampus::recall::eval::regressions;
use hippocampus::recall::{EmbeddingEngine, ModelManager};
use hippocampus::schemas::{
    CorpusFile, EvalCategory, EvalEngine, EvalFile, EvalReport, content_sha256,
};
use hippocampus::services::{EvalMeta, EvalService, check_identity};
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{OwnerVectors, Storage};
use tempfile::TempDir;

const NOISE_SIGMA: f32 = 0.0057;
const TRIALS: u64 = 10;
const STOP: &[&str] = &[
    "that", "this", "with", "from", "when", "what", "were", "which", "their", "into", "about",
    "para", "como", "pero", "esta", "este", "esos", "esas", "cuando", "donde", "porque", "sobre",
    "entre", "desde", "hasta", "toda", "todo", "todos", "tengo", "tiene", "hace", "have", "been",
];

struct Fixture {
    queries: Vec<u8>,
    corpus: Vec<u8>,
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/eval")
        .join(name)
}

fn load() -> Fixture {
    Fixture {
        queries: std::fs::read(fixture_path("queries.yaml")).unwrap(),
        corpus: std::fs::read(fixture_path("corpus.yaml")).unwrap(),
    }
}

fn terms(text: &str) -> HashSet<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= 4 && !STOP.contains(t))
        .map(str::to_owned)
        .collect()
}

fn target_terms(corpus: &CorpusFile, nodes: &[String], docs: &[String]) -> HashSet<String> {
    let mut out = HashSet::new();
    for entry in &corpus.entries {
        for e in &entry.remember.entities {
            let name = e.name.as_deref().unwrap_or_default();
            if nodes.iter().any(|n| fold(n) == fold(name)) {
                out.extend(terms(name));
                out.extend(e.aliases.iter().flat_map(|a| terms(a)));
                out.extend(terms(e.summary.as_deref().unwrap_or_default()));
            }
        }
        if let (Some(key), Some(text)) = (&entry.key, &entry.remember.text)
            && docs.contains(key)
        {
            out.extend(terms(text));
        }
    }
    out
}

#[test]
fn files_parse_and_check() {
    let f = load();
    let queries = EvalFile::parse(&f.queries).unwrap();
    let corpus = CorpusFile::parse(&f.corpus).unwrap();
    assert!(queries.check().is_empty());
    assert!(corpus.check().is_empty());
    assert_eq!(corpus.as_of, "2026-07-01");
}

#[test]
fn sizes_and_categories() {
    let f = load();
    let queries = EvalFile::parse(&f.queries).unwrap();
    let corpus = CorpusFile::parse(&f.corpus).unwrap();
    assert_eq!(queries.queries.len(), 48);
    let mut per: BTreeMap<EvalCategory, usize> = BTreeMap::new();
    for q in &queries.queries {
        *per.entry(q.category).or_default() += 1;
    }
    assert_eq!(per.len(), 6);
    assert!(per.values().all(|n| *n == 8), "{per:?}");
    let docs = corpus
        .entries
        .iter()
        .filter(|e| e.remember.text.is_some())
        .count();
    assert!((75..=85).contains(&docs), "{docs} documents");
}

#[test]
fn documents_are_dated_within_range() {
    let corpus = CorpusFile::parse(&load().corpus).unwrap();
    for entry in corpus.entries.iter().filter(|e| e.remember.text.is_some()) {
        let at = entry.remember.occurred_at.as_deref().unwrap();
        assert!(("2024"..="2026-06-30").contains(&at), "{at}");
    }
}

#[test]
fn paraphrase_queries_share_no_terms_with_targets() {
    let f = load();
    let queries = EvalFile::parse(&f.queries).unwrap();
    let corpus = CorpusFile::parse(&f.corpus).unwrap();
    for q in queries
        .queries
        .iter()
        .filter(|q| q.category == EvalCategory::Paraphrase)
    {
        let shared: Vec<_> = terms(&q.q)
            .intersection(&target_terms(&corpus, &q.expect_nodes, &q.expect_docs))
            .cloned()
            .collect();
        assert!(shared.is_empty(), "{}: shares {shared:?}", q.id);
    }
}

#[test]
fn baseline_matches_committed_files() {
    let f = load();
    let raw = std::fs::read(fixture_path("queries.baseline.json")).unwrap();
    let base: EvalReport = serde_json::from_slice(&raw).unwrap();
    assert_eq!(base.v, 2);
    assert!(base.overall.output.is_some());
    assert!(base.queries.iter().all(|q| q.output.is_some()));
    assert_eq!(base.engine, EvalEngine::Sqlite);
    assert_eq!(base.queries_sha256, content_sha256(&f.queries));
    assert_eq!(base.corpus_sha256, Some(content_sha256(&f.corpus)));
    assert_eq!(base.counts.queries, 48);
}

async fn seeded() -> (TempDir, Arc<dyn Storage>, hippocampus::services::DocKeys) {
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> = Arc::new(
        SqliteStorage::open(&dir.path().join("eval.db"))
            .await
            .unwrap(),
    );
    let corpus = CorpusFile::parse(&load().corpus).unwrap();
    let keys = EvalService::seed(&storage, corpus).await.unwrap();
    (dir, storage, keys)
}

async fn evaluate(
    storage: Arc<dyn Storage>,
    engine: Option<Arc<EmbeddingEngine>>,
    keys: &hippocampus::services::DocKeys,
) -> EvalReport {
    let f = load();
    let queries = EvalFile::parse(&f.queries).unwrap();
    let as_of = CorpusFile::parse(&f.corpus).unwrap().as_of_ms().unwrap();
    let service = EvalService::open(storage, engine).await.unwrap();
    let run = service.run(&queries, keys, as_of).await.unwrap();
    service.report(
        run,
        EvalMeta {
            engine: EvalEngine::Sqlite,
            queries_sha256: content_sha256(&f.queries),
            corpus_sha256: Some(content_sha256(&f.corpus)),
        },
    )
}

#[tokio::test]
async fn every_expectation_resolves() {
    let (_dir, storage, keys) = seeded().await;
    let report = evaluate(storage, None, &keys).await;
    assert_eq!(report.counts.queries, 48);
    assert!(
        (45..=55).contains(&report.counts.nodes),
        "{:?}",
        report.counts
    );
    assert!((75..=85).contains(&report.counts.documents));
}

fn model_dir() -> Option<PathBuf> {
    std::env::var_os("HIPPOCAMPUS_MODEL_DIR").map(PathBuf::from)
}

struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    fn gauss(&mut self) -> f32 {
        let (a, b) = (self.unit(), self.unit());
        ((-2.0 * a.ln()).sqrt() * (std::f64::consts::TAU * b).cos()) as f32
    }
}

fn perturb(v: &[f32], rng: &mut Rng) -> (Vec<f32>, f64) {
    let noisy: Vec<f32> = v.iter().map(|x| x + NOISE_SIGMA * rng.gauss()).collect();
    let norm = noisy.iter().map(|x| x * x).sum::<f32>().sqrt();
    let out: Vec<f32> = noisy.iter().map(|x| x / norm).collect();
    let (dot, na) = v.iter().zip(&out).fold((0.0f64, 0.0f64), |(d, n), (a, b)| {
        (d + f64::from(*a * *b), n + f64::from(*a * *a))
    });
    (out, dot / na.sqrt())
}

fn changed_groups(base: &EvalReport, cur: &EvalReport) -> Vec<String> {
    let mut out = Vec::new();
    if base.overall != cur.overall {
        out.push("overall".to_owned());
    }
    for (cat, m) in &base.by_category {
        if cur.by_category.get(cat) != Some(m) {
            out.push(cat.label().to_owned());
        }
    }
    for (lang, m) in &base.by_lang {
        if cur.by_lang.get(lang) != Some(m) {
            out.push(format!("lang {lang}"));
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn noise_stability() {
    let Some(dir) = model_dir() else {
        println!("skipped: HIPPOCAMPUS_MODEL_DIR not set");
        return;
    };
    let engine =
        Arc::new(EmbeddingEngine::load(&ModelManager::new(dir).verify().unwrap()).unwrap());
    let raw = std::fs::read(fixture_path("queries.baseline.json")).unwrap();
    let committed: EvalReport = serde_json::from_slice(&raw).unwrap();
    let (_dir, storage, keys) = seeded().await;

    let clean = evaluate(storage.clone(), Some(engine.clone()), &keys).await;
    check_identity(&committed, &clean).unwrap();
    assert_eq!(regressions(&committed, &clean), vec![]);

    let version = index_version();
    let originals = storage.load_embeddings(&version).await.unwrap();
    assert!(!originals.is_empty());
    let mut failed = Vec::new();
    for trial in 1..=TRIALS {
        let mut rng = Rng(trial.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let (mut cos_sum, mut n) = (0.0, 0u32);
        let rows: Vec<OwnerVectors> = originals
            .iter()
            .map(|row| {
                let mut row = row.clone();
                for chunk in &mut row.chunks {
                    let (v, cos) = perturb(&chunk.vector, &mut rng);
                    chunk.vector = v;
                    cos_sum += cos;
                    n += 1;
                }
                row
            })
            .collect();
        storage.put_embeddings(&version, &rows).await.unwrap();
        let cur = evaluate(storage.clone(), Some(engine.clone()), &keys).await;
        check_identity(&committed, &cur).unwrap();
        let mean_cos = cos_sum / f64::from(n);
        assert!((0.99..0.999).contains(&mean_cos), "mean cosine {mean_cos}");
        let regs = regressions(&committed, &cur);
        println!(
            "trial {trial}: cos {mean_cos:.4} changed {:?} regressions {regs:?}",
            changed_groups(&committed, &cur)
        );
        if !regs.is_empty() {
            failed.push(trial);
        }
    }
    assert!(failed.is_empty(), "gate tripped in trials {failed:?}");
}
