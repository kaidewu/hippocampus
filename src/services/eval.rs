use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::memory::ServiceError;
use super::{Indexer, MemoryService, RecallService, SemanticError, SemanticService};
use crate::domain::fold;
use crate::mcp::render_recall::{RenderedRecall, Tier, len, render_recall};
use crate::recall::EmbeddingEngine;
use crate::recall::chunk::index_version;
use crate::recall::eval::{K, aggregate};
use crate::schemas::eval::{QueryLegs, REPORT_VERSION, content_sha256};
use crate::schemas::remember::DocStatus;
use crate::schemas::{
    CorpusFile, EvalCounts, EvalEngine, EvalFile, EvalReport, QueryOutput, QueryResult,
    RecallInput, SemanticState,
};
use crate::storage::{SnapshotRows, Storage, StorageError};

pub type DocKeys = HashMap<String, Uuid>;

#[derive(Debug, thiserror::Error)]
pub enum EvalError {
    #[error("query {id:?}: {what}")]
    Query { id: String, what: String },
    #[error("corpus {}: {what}", entry_label(*.entry))]
    Corpus { entry: usize, what: String },
    #[error("query {id:?}: {field}[{index}]: {what}")]
    Expectation {
        id: String,
        field: &'static str,
        index: usize,
        what: &'static str,
    },
    #[error("baseline does not match this run: {field} differs")]
    BaselineMismatch { field: &'static str },
    #[error("unsupported baseline version {0}")]
    BaselineVersion(u8),
    #[error("semantic search is not on; eval numbers need the embedding model")]
    SemanticOff,
    #[error("--engine pg needs --database-url or HIPPOCAMPUS_DATABASE_URL")]
    DatabaseUrlMissing,
    #[error("--engine pg needs --corpus: it loads the fixture into a fresh schema")]
    PgNeedsCorpus,
    #[error("report has no per-leg data; rerun both engines with --corpus and --json")]
    LegsMissing,
    #[error(transparent)]
    Parity(#[from] ParityError),
    #[error("refusing to use a path inside a git repository for real data")]
    InsideRepository,
    #[error("cannot parse {file} file: {message}")]
    Parse { file: &'static str, message: String },
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Service(#[from] ServiceError),
    #[error(transparent)]
    Semantic(#[from] SemanticError),
}

fn entry_label(entry: usize) -> String {
    match entry {
        0 => "file".to_owned(),
        n => format!("entry {n}"),
    }
}

impl EvalError {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Query { .. } => "query",
            Self::Corpus { .. } => "corpus",
            Self::Expectation { .. } => "expectation",
            Self::BaselineMismatch { .. } => "baseline_mismatch",
            Self::BaselineVersion(_) => "baseline_version",
            Self::SemanticOff => "semantic_off",
            Self::DatabaseUrlMissing => "database_url_missing",
            Self::PgNeedsCorpus => "pg_needs_corpus",
            Self::LegsMissing => "legs_missing",
            Self::Parity(_) => "parity",
            Self::InsideRepository => "inside_repository",
            Self::Parse { .. } => "parse",
            Self::Io { .. } => "io",
            Self::Storage(_) => "storage",
            Self::Service(_) => "service",
            Self::Semantic(_) => "semantic",
        }
    }
}

#[derive(Clone, Debug)]
pub struct EvalMeta {
    pub engine: EvalEngine,
    pub queries_sha256: String,
    pub corpus_sha256: Option<String>,
}

#[derive(Clone, Debug)]
pub struct EvalRun {
    pub results: Vec<QueryResult>,
    pub counts: EvalCounts,
    pub as_of_ms: i64,
    pub semantic: SemanticState,
    pub legs: Vec<QueryLegs>,
}

pub struct EvalService {
    pub(crate) storage: Arc<dyn Storage>,
    pub(crate) recall: RecallService,
    version: String,
    with_legs: bool,
}

fn corpus_error(entry: usize, what: impl Into<String>) -> EvalError {
    EvalError::Corpus {
        entry,
        what: what.into(),
    }
}

impl EvalService {
    pub async fn seed(
        storage: &Arc<dyn Storage>,
        corpus: CorpusFile,
    ) -> Result<DocKeys, EvalError> {
        if let Some((entry, what)) = corpus.check().into_iter().next() {
            return Err(corpus_error(entry, what));
        }
        let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off())).await?;
        let mut keys = DocKeys::new();
        for (i, item) in corpus.entries.into_iter().enumerate() {
            let entry = i + 1;
            let outcome = match memory.remember(item.remember, "eval").await {
                Ok(outcome) => outcome,
                Err(ServiceError::Invalid(issues)) => {
                    let paths: Vec<String> = issues.into_iter().map(|f| f.path).collect();
                    return Err(corpus_error(
                        entry,
                        format!("rejected: {}", paths.join(", ")),
                    ));
                }
                Err(other) => return Err(other.into()),
            };
            let (Some(key), Some(doc)) = (item.key, outcome.document) else {
                continue;
            };
            if doc.status == DocStatus::Duplicate {
                return Err(corpus_error(entry, "duplicate document"));
            }
            let prefix = doc.handle.split_once(':').map_or("", |(_, key)| key);
            match storage.documents_by_prefix(prefix).await?.as_slice() {
                [only] => keys.insert(key, only.id),
                _ => return Err(corpus_error(entry, "document not found after write")),
            };
        }
        Ok(keys)
    }

    pub async fn open(
        storage: Arc<dyn Storage>,
        engine: Option<Arc<EmbeddingEngine>>,
    ) -> Result<Self, EvalError> {
        let version = index_version();
        let semantic = Arc::new(SemanticService::open(storage.as_ref(), engine, &version).await?);
        Indexer::new(storage.clone(), semantic.clone(), version.clone())
            .pass(&CancellationToken::new())
            .await?;
        let recall = RecallService::open(storage.clone(), semantic).await?;
        Ok(Self {
            storage,
            recall,
            version,
            with_legs: false,
        })
    }

    pub fn with_legs(mut self) -> Self {
        self.with_legs = true;
        self
    }

    async fn legs(&self, id: &str, input: &RecallInput) -> Result<QueryLegs, EvalError> {
        let prepared = self.recall.prepare_at(input).await?;
        let ix = &prepared.ix;
        let top = |idx: &[u32]| idx.iter().take(K as usize).copied().collect::<Vec<u32>>();
        let node_labels = |idx: &[u32]| -> Vec<String> {
            top(idx)
                .into_iter()
                .map(|n| leg_label(&fold(&ix.nodes[n as usize].name)))
                .collect()
        };
        let doc_labels = |idx: Vec<u32>| async move {
            let mut out = Vec::with_capacity(idx.len());
            for d in idx {
                let row = self.storage.document(ix.docs[d as usize].doc.id).await?;
                out.push(leg_label(row.as_ref().map_or("", |r| r.text.as_str())));
            }
            Ok::<_, EvalError>(out)
        };
        let vector = prepared.vector.as_ref();
        Ok(QueryLegs {
            id: id.to_owned(),
            vector_nodes: vector.map_or_else(Vec::new, |v| node_labels(&v.nodes)),
            vector_docs: doc_labels(vector.map_or_else(Vec::new, |v| top(&v.docs))).await?,
            fts_nodes: node_labels(&prepared.fts.nodes),
            fts_docs: doc_labels(top(&prepared.fts.docs)).await?,
        })
    }

    pub async fn run(
        &self,
        file: &EvalFile,
        keys: &DocKeys,
        as_of_ms: i64,
    ) -> Result<EvalRun, EvalError> {
        if let Some((id, what)) = file.check().into_iter().next() {
            return Err(EvalError::Query { id, what });
        }
        let snapshot = self.storage.recall_snapshot().await?;
        let expected = resolve(file, keys, &snapshot)?;
        let mut semantic = SemanticState::On;
        let mut results = Vec::with_capacity(file.queries.len());
        let mut legs = Vec::new();
        for (q, (nodes, docs)) in file.queries.iter().zip(expected) {
            let input = RecallInput {
                query: q.q.clone(),
                focus: Vec::new(),
                max_chars: None,
            };
            if self.with_legs {
                legs.push(self.legs(&q.id, &input).await?);
            }
            let out = self.recall.recall_at(input, as_of_ms).await?;
            if out.semantic != SemanticState::On {
                semantic = out.semantic;
            }
            let node_ranks = ranks(&nodes, out.nodes.iter().map(|n| n.handle.as_str()));
            let doc_ranks = ranks(&docs, out.docs.iter().map(|d| d.handle.as_str()));
            let output = query_output(&render_recall(&out), &node_ranks, &doc_ranks);
            results.push(QueryResult {
                id: q.id.clone(),
                category: q.category,
                lang: q.lang.clone(),
                node_ranks,
                doc_ranks,
                output: Some(output),
            });
        }
        let counts = EvalCounts {
            nodes: snapshot.nodes.len() as u32,
            documents: snapshot.docs.len() as u32,
            queries: results.len() as u32,
        };
        Ok(EvalRun {
            results,
            counts,
            as_of_ms,
            semantic,
            legs,
        })
    }

    pub fn report(&self, run: EvalRun, meta: EvalMeta) -> EvalReport {
        let (overall, by_category, by_lang) = aggregate(&run.results);
        EvalReport {
            v: REPORT_VERSION,
            engine: meta.engine,
            queries_sha256: meta.queries_sha256,
            corpus_sha256: meta.corpus_sha256,
            index_version: self.version.clone(),
            as_of_ms: run.as_of_ms,
            counts: run.counts,
            overall,
            by_category,
            by_lang,
            queries: run.results,
        }
    }
}

pub(crate) type Expected = (Vec<String>, Vec<String>);

fn handle_key<'a>(value: &'a str, tag: &str) -> Option<&'a str> {
    let trimmed = value.trim();
    let (kind, key) = trimmed.split_once(':')?;
    kind.eq_ignore_ascii_case(tag).then_some(key)
}

fn unique<'a>(
    mut matches: impl Iterator<Item = &'a str>,
    id: &str,
    field: &'static str,
    index: usize,
) -> Result<String, EvalError> {
    let fail = |what| EvalError::Expectation {
        id: id.to_owned(),
        field,
        index,
        what,
    };
    match (matches.next(), matches.next()) {
        (Some(only), None) => Ok(only.to_owned()),
        (None, _) => Err(fail("unknown")),
        _ => Err(fail("ambiguous")),
    }
}

pub(crate) fn resolve(
    file: &EvalFile,
    keys: &DocKeys,
    snap: &SnapshotRows,
) -> Result<Vec<Expected>, EvalError> {
    let mut out = Vec::with_capacity(file.queries.len());
    for q in &file.queries {
        let mut nodes = Vec::new();
        for (i, value) in q.expect_nodes.iter().enumerate() {
            let hits: Vec<&str> = match handle_key(value, "n") {
                Some(key) => snap
                    .nodes
                    .iter()
                    .map(|n| n.handle_key.as_str())
                    .filter(|h| !key.is_empty() && h.starts_with(&key.to_lowercase()))
                    .collect(),
                None => {
                    let want = fold(value);
                    let named = snap.nodes.iter().filter(|n| fold(&n.name) == want);
                    named.map(|n| n.handle_key.as_str()).collect()
                }
            };
            nodes.push(unique(hits.into_iter(), &q.id, "expect_nodes", i)?);
        }
        let mut docs = Vec::new();
        for (i, value) in q.expect_docs.iter().enumerate() {
            let hits: Vec<&str> = match handle_key(value, "d") {
                Some(key) => snap
                    .docs
                    .iter()
                    .map(|d| d.doc.handle_key.as_str())
                    .filter(|h| !key.is_empty() && h.starts_with(&key.to_lowercase()))
                    .collect(),
                None => {
                    let id = keys.get(value).ok_or_else(|| EvalError::Expectation {
                        id: q.id.clone(),
                        field: "expect_docs",
                        index: i,
                        what: if keys.is_empty() {
                            "needs --corpus"
                        } else {
                            "unknown"
                        },
                    })?;
                    let found = snap.docs.iter().filter(|d| d.doc.id == *id);
                    found.map(|d| d.doc.handle_key.as_str()).collect()
                }
            };
            docs.push(unique(hits.into_iter(), &q.id, "expect_docs", i)?);
        }
        out.push((nodes, docs));
    }
    Ok(out)
}

pub(crate) fn ranks<'a>(
    expected: &[String],
    output: impl Iterator<Item = &'a str> + Clone,
) -> Vec<Option<u32>> {
    expected
        .iter()
        .map(|want| {
            output
                .clone()
                .position(|h| {
                    h.split_once(':')
                        .is_some_and(|(_, key)| !key.is_empty() && want.starts_with(key))
                })
                .map(|p| p as u32 + 1)
        })
        .collect()
}

fn query_output(
    rendered: &RenderedRecall,
    node_ranks: &[Option<u32>],
    doc_ranks: &[Option<u32>],
) -> QueryOutput {
    let placed = |tiers: &[Option<Tier>], ranks: &[Option<u32>]| -> Vec<Tier> {
        ranks
            .iter()
            .flatten()
            .filter_map(|&r| tiers.get(r.checked_sub(1)? as usize).copied().flatten())
            .collect()
    };
    let mut visible = placed(&rendered.nodes, node_ranks);
    visible.extend(placed(&rendered.docs, doc_ranks));
    QueryOutput {
        visible: visible.len() as u32,
        detail: visible.iter().filter(|&&t| t == Tier::Detail).count() as u32,
        chars: len(&rendered.text) as u32,
    }
}

pub fn check_identity(base: &EvalReport, cur: &EvalReport) -> Result<(), EvalError> {
    let checks = [
        ("v", base.v == cur.v),
        ("engine", base.engine == cur.engine),
        ("queries_sha256", base.queries_sha256 == cur.queries_sha256),
        ("corpus_sha256", base.corpus_sha256 == cur.corpus_sha256),
    ];
    match checks.into_iter().find(|(_, same)| !same) {
        Some((field, _)) => Err(EvalError::BaselineMismatch { field }),
        None => Ok(()),
    }
}

fn leg_label(content: &str) -> String {
    content_sha256(content.as_bytes())[..16].to_owned()
}

pub const MIN_FTS_OVERLAP: f64 = 0.8;
pub const MAX_FUSED_DELTA: f64 = 0.03;

#[derive(Debug, PartialEq)]
pub enum ParityBreach {
    VectorLeg {
        query: String,
        leg: &'static str,
    },
    FtsOverlap {
        measured: f64,
        min: f64,
    },
    FusedDelta {
        metric: &'static str,
        sqlite: Option<f64>,
        pg: Option<f64>,
        max: f64,
    },
}

impl std::fmt::Display for ParityBreach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cell = |v: &Option<f64>| v.map_or_else(|| "-".to_owned(), |v| format!("{v:.3}"));
        match self {
            Self::VectorLeg { query, leg } => {
                write!(f, "vector leg {leg} differs on query {query:?}")
            }
            Self::FtsOverlap { measured, min } => {
                write!(f, "FTS overlap@{K} {measured:.3} is below {min:.3}")
            }
            Self::FusedDelta {
                metric,
                sqlite,
                pg,
                max,
            } => write!(
                f,
                "fused {metric} differs: sqlite {} vs pg {} (max {max:.3})",
                cell(sqlite),
                cell(pg)
            ),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("parity gate failed: {}", join(.0))]
pub struct ParityError(pub Vec<ParityBreach>);

fn join(breaches: &[ParityBreach]) -> String {
    breaches
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParityNumbers {
    pub fts_overlap: f64,
    pub node_delta: f64,
    pub doc_delta: f64,
}

fn overlap(a: &[String], b: &[String]) -> Option<f64> {
    let longest = a.len().max(b.len());
    (longest > 0).then(|| a.iter().filter(|x| b.contains(x)).count() as f64 / longest as f64)
}

fn delta(
    metric: &'static str,
    sqlite: Option<f64>,
    pg: Option<f64>,
    breaches: &mut Vec<ParityBreach>,
) -> f64 {
    let diff = match (sqlite, pg) {
        (Some(a), Some(b)) => (a - b).abs(),
        (None, None) => 0.0,
        _ => f64::INFINITY,
    };
    if diff > MAX_FUSED_DELTA {
        breaches.push(ParityBreach::FusedDelta {
            metric,
            sqlite,
            pg,
            max: MAX_FUSED_DELTA,
        });
    }
    diff
}

pub fn compare_parity(
    sqlite: (&EvalReport, &[QueryLegs]),
    pg: (&EvalReport, &[QueryLegs]),
) -> Result<ParityNumbers, EvalError> {
    let ((base, base_legs), (cur, cur_legs)) = (sqlite, pg);
    let identical = [
        ("v", base.v == cur.v),
        ("queries_sha256", base.queries_sha256 == cur.queries_sha256),
        ("corpus_sha256", base.corpus_sha256 == cur.corpus_sha256),
    ];
    if let Some((field, _)) = identical.into_iter().find(|(_, same)| !same) {
        return Err(EvalError::BaselineMismatch { field });
    }
    if base_legs.is_empty() || base_legs.len() != cur_legs.len() {
        return Err(EvalError::LegsMissing);
    }
    let mut breaches = Vec::new();
    let mut overlaps = Vec::new();
    for (a, b) in base_legs.iter().zip(cur_legs) {
        if a.id != b.id {
            return Err(EvalError::LegsMissing);
        }
        for (leg, same) in [
            ("nodes", a.vector_nodes == b.vector_nodes),
            ("docs", a.vector_docs == b.vector_docs),
        ] {
            if !same {
                breaches.push(ParityBreach::VectorLeg {
                    query: a.id.clone(),
                    leg,
                });
            }
        }
        overlaps.extend(overlap(&a.fts_nodes, &b.fts_nodes));
        overlaps.extend(overlap(&a.fts_docs, &b.fts_docs));
    }
    let fts_overlap = match overlaps.len() {
        0 => 1.0,
        n => overlaps.iter().sum::<f64>() / n as f64,
    };
    if fts_overlap < MIN_FTS_OVERLAP {
        breaches.push(ParityBreach::FtsOverlap {
            measured: fts_overlap,
            min: MIN_FTS_OVERLAP,
        });
    }
    let node_delta = delta(
        "node R@10",
        base.overall.node_r10,
        cur.overall.node_r10,
        &mut breaches,
    );
    let doc_delta = delta(
        "doc R@10",
        base.overall.doc_r10,
        cur.overall.doc_r10,
        &mut breaches,
    );
    if !breaches.is_empty() {
        return Err(ParityError(breaches).into());
    }
    Ok(ParityNumbers {
        fts_overlap,
        node_delta,
        doc_delta,
    })
}
