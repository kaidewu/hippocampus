use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use super::eval::{DocKeys, EvalError, EvalService, ranks as rank_positions, resolve};
use super::recall::Prepared;
use crate::cli::config::write_private_file;
use crate::cli::eval::{inside_repository, private_tempdir};
use crate::domain::NodeType;
use crate::recall::EmbeddingEngine;
use crate::recall::eval::{aggregate, query_metrics};
use crate::recall::index::doc_date_ms;
use crate::recall::score::{HUB_DEGREE, Params, rank};
use crate::recall::tune::{
    BOOTSTRAP_SEED, Decision, MetricSet, QueryPair, RESAMPLES, Rule, Split, bootstrap_lower,
    coordinate_ascent, decide, j_q, parsimony, shared_terms,
};
use crate::schemas::tune::SWEEP_VERSION;
use crate::schemas::{
    Card, Change, EvalCategory, EvalFile, JSet, Metrics, ParamSet, QueryResult, RecallInput,
    ReviewFile, ReviewRow, ReviewStatus, SweepReport, SweepRule, TargetFile, WinLoss,
};
use crate::storage::sqlite::SqliteStorage;
use crate::storage::{SnapshotRows, Storage, StorageError};

const MAX_OUT_NODES: usize = 150;
const MAX_OUT_DOCS: usize = 100;
pub const QUOTA: usize = 10;
pub const MIN_DOC_CHARS: usize = 200;
const EXCERPT_CHARS: usize = 600;
const MAX_DOC_NODES: usize = 2;
const LOG_ORDER: [EvalCategory; 6] = [
    EvalCategory::Paraphrase,
    EvalCategory::Spanish,
    EvalCategory::Mixed,
    EvalCategory::Lexicon,
    EvalCategory::Entity,
    EvalCategory::Document,
];
const ORDER: [EvalCategory; 6] = [
    EvalCategory::Lexicon,
    EvalCategory::Entity,
    EvalCategory::Paraphrase,
    EvalCategory::Spanish,
    EvalCategory::Mixed,
    EvalCategory::Document,
];

#[derive(Debug, thiserror::Error)]
pub enum TuneError {
    #[error("{0} review rows are still pending")]
    Pending(usize),
    #[error("word overlap in {}", .0.join(", "))]
    Overlap(Vec<String>),
    #[error("no queries to sweep")]
    NoQueries,
    #[error("date must be digits and dashes only")]
    BadDate,
    #[error("query {0:?} has no card or review row, or its category differs")]
    Unmatched(String),
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    Eval(#[from] EvalError),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

pub struct NodeInfo {
    pub handle_key: String,
    pub node_type: NodeType,
    pub name: String,
    pub aliases: Vec<String>,
    pub summary: Option<String>,
    pub degree: u32,
}

pub struct DocInfo {
    pub handle_key: String,
    pub lang: String,
    pub text: String,
    pub date_ms: i64,
    pub nodes: Vec<String>,
}

pub struct Corpus {
    rows: SnapshotRows,
    pub nodes: Vec<NodeInfo>,
    pub docs: Vec<DocInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StratumCount {
    pub category: EvalCategory,
    pub stratum: String,
    pub count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlap {
    pub id: String,
    pub category: EvalCategory,
    pub shared: usize,
}

impl Overlap {
    pub fn violation(&self) -> bool {
        self.shared > 0 && !matches!(self.category, EvalCategory::Lexicon | EvalCategory::Entity)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinalizeSummary {
    pub reviewed: usize,
    pub ok: usize,
    pub edited: usize,
    pub rejected: usize,
    pub kept: usize,
    pub kept_per_category: BTreeMap<EvalCategory, usize>,
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> TuneError + '_ {
    |source| TuneError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn write_guarded(path: &Path, bytes: &[u8]) -> Result<(), TuneError> {
    if inside_repository(path) {
        return Err(EvalError::InsideRepository.into());
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(dir).map_err(io_err(dir))?;
    }
    write_private_file(path, bytes).map_err(io_err(path))
}

impl Corpus {
    pub async fn load(db: &Path) -> Result<Self, TuneError> {
        let tmp = private_tempdir().map_err(io_err(db))?;
        let storage = SqliteStorage::snapshot(db, &tmp.path().join("snapshot.db")).await?;
        let corpus = Self::read(&storage).await;
        storage.close().await;
        corpus
    }

    pub async fn read(storage: &dyn Storage) -> Result<Self, TuneError> {
        let rows = storage.recall_snapshot().await?;
        let mut degree: HashMap<_, u32> = HashMap::new();
        for e in rows.edges.iter().filter(|e| e.src != e.dst) {
            *degree.entry(e.src).or_default() += 1;
            *degree.entry(e.dst).or_default() += 1;
        }
        let mut nodes = Vec::with_capacity(rows.nodes.len());
        for n in &rows.nodes {
            let Some(card) = storage.node_card(n.id).await? else {
                continue;
            };
            nodes.push(NodeInfo {
                handle_key: n.handle_key.clone(),
                node_type: n.node_type,
                name: n.name.clone(),
                aliases: card.aliases,
                summary: card.summary.filter(|s| !s.trim().is_empty()),
                degree: degree.get(&n.id).copied().unwrap_or(0),
            });
        }
        let mut docs = Vec::with_capacity(rows.docs.len());
        for d in &rows.docs {
            let Some(row) = storage.document(d.doc.id).await? else {
                continue;
            };
            let linked = storage.document_nodes(d.doc.id).await?;
            docs.push(DocInfo {
                handle_key: d.doc.handle_key.clone(),
                lang: row.lang.as_str().to_owned(),
                text: row.text,
                date_ms: doc_date_ms(d.occurred_at.as_deref(), d.created_at),
                nodes: linked
                    .into_iter()
                    .filter(|n| n.node_type != NodeType::Self_)
                    .map(|n| n.handle_key)
                    .collect(),
            });
        }
        nodes.sort_by(|a, b| a.handle_key.cmp(&b.handle_key));
        docs.sort_by(|a, b| a.handle_key.cmp(&b.handle_key));
        Ok(Self { rows, nodes, docs })
    }

    fn node(&self, key: &str) -> Option<&NodeInfo> {
        self.nodes.iter().find(|n| n.handle_key == key)
    }

    fn doc(&self, key: &str) -> Option<&DocInfo> {
        self.docs.iter().find(|d| d.handle_key == key)
    }
}

struct Candidate {
    stratum: String,
    node: Option<usize>,
    doc: Option<usize>,
    key: String,
}

fn order_hash(seed: u64, key: &str) -> Vec<u8> {
    Sha256::digest(format!("{seed}:{key}")).to_vec()
}

fn terciles(sorted_keys: Vec<String>) -> HashMap<String, usize> {
    let n = sorted_keys.len();
    sorted_keys
        .into_iter()
        .enumerate()
        .map(|(rank, key)| (key, rank * 3 / n))
        .collect()
}

fn round_robin(cands: Vec<Candidate>, seed: u64, used: &HashSet<String>) -> Vec<Candidate> {
    let mut groups: BTreeMap<String, Vec<(Vec<u8>, Candidate)>> = BTreeMap::new();
    for c in cands.into_iter().filter(|c| !used.contains(&c.key)) {
        groups
            .entry(c.stratum.clone())
            .or_default()
            .push((order_hash(seed, &c.key), c));
    }
    for g in groups.values_mut() {
        g.sort_by(|a, b| a.0.cmp(&b.0));
        g.reverse();
    }
    let mut picked = Vec::new();
    while picked.len() < QUOTA && groups.values().any(|g| !g.is_empty()) {
        for g in groups.values_mut() {
            if picked.len() < QUOTA
                && let Some((_, c)) = g.pop()
            {
                picked.push(c);
            }
        }
    }
    picked
}

fn query_lang(lang: &str) -> String {
    match lang {
        "und" => "en".to_owned(),
        other => other.to_owned(),
    }
}

impl Corpus {
    fn candidates(&self, category: EvalCategory) -> Vec<Candidate> {
        let eligible: Vec<usize> = (0..self.nodes.len())
            .filter(|&i| {
                let n = &self.nodes[i];
                n.node_type != NodeType::Self_ && n.degree <= HUB_DEGREE
            })
            .collect();
        let mut by_degree = eligible.clone();
        by_degree.sort_by_key(|&i| (self.nodes[i].degree, self.nodes[i].handle_key.clone()));
        let node_tercile = terciles(
            by_degree
                .iter()
                .map(|&i| self.nodes[i].handle_key.clone())
                .collect(),
        );
        let mut by_age: Vec<usize> = (0..self.docs.len())
            .filter(|&i| self.docs[i].text.chars().count() >= MIN_DOC_CHARS)
            .collect();
        by_age.sort_by_key(|&i| (self.docs[i].date_ms, self.docs[i].handle_key.clone()));
        let doc_tercile = terciles(
            by_age
                .iter()
                .map(|&i| self.docs[i].handle_key.clone())
                .collect(),
        );

        let node_pick = |keep: &dyn Fn(&NodeInfo) -> bool| -> Vec<Candidate> {
            eligible
                .iter()
                .filter(|&&i| keep(&self.nodes[i]))
                .map(|&i| {
                    let n = &self.nodes[i];
                    Candidate {
                        stratum: format!(
                            "{}/t{}",
                            n.node_type.as_str(),
                            node_tercile[&n.handle_key]
                        ),
                        node: Some(i),
                        doc: None,
                        key: format!("n:{}", n.handle_key),
                    }
                })
                .collect()
        };
        let doc_pick = |keep: &dyn Fn(&DocInfo) -> bool| -> Vec<Candidate> {
            by_age
                .iter()
                .filter(|&&i| keep(&self.docs[i]))
                .map(|&i| {
                    let d = &self.docs[i];
                    Candidate {
                        stratum: format!("{}/t{}", d.lang, doc_tercile[&d.handle_key]),
                        node: None,
                        doc: Some(i),
                        key: format!("d:{}", d.handle_key),
                    }
                })
                .collect()
        };
        match category {
            EvalCategory::Lexicon => node_pick(&|n| n.node_type == NodeType::Term),
            EvalCategory::Entity => node_pick(&|n| {
                matches!(
                    n.node_type,
                    NodeType::Person | NodeType::Place | NodeType::Brand
                )
            }),
            EvalCategory::Paraphrase | EvalCategory::Spanish => node_pick(&|n| n.summary.is_some()),
            EvalCategory::Mixed => doc_pick(&|d| d.lang == "es"),
            EvalCategory::Document => doc_pick(&|_| true),
        }
    }

    fn card(&self, id: String, category: EvalCategory, c: &Candidate) -> Card {
        let mut card = Card {
            card: id,
            category,
            target: c.key.clone(),
            lang: "en".to_owned(),
            name: None,
            aliases: Vec::new(),
            summary: None,
            excerpt: None,
            expect_nodes: Vec::new(),
        };
        if let Some(n) = c.node.map(|i| &self.nodes[i]) {
            card.name = Some(n.name.clone());
            card.aliases = n.aliases.clone();
            card.summary = n.summary.clone();
            if category == EvalCategory::Spanish {
                card.lang = "es".to_owned();
            }
        } else if let Some(d) = c.doc.map(|i| &self.docs[i]) {
            card.excerpt = Some(d.text.chars().take(EXCERPT_CHARS).collect());
            card.lang = if category == EvalCategory::Mixed {
                "mixed".to_owned()
            } else {
                query_lang(&d.lang)
            };
            if category != EvalCategory::Document {
                let linked = d.nodes.iter().take(MAX_DOC_NODES);
                card.expect_nodes = linked.map(|k| format!("n:{k}")).collect();
            }
        }
        card
    }

    pub fn targets(&self, seed: u64) -> (TargetFile, Vec<StratumCount>) {
        let mut used = HashSet::new();
        let mut cards = Vec::new();
        let mut counts: BTreeMap<(EvalCategory, String), usize> = BTreeMap::new();
        for category in ORDER {
            for c in round_robin(self.candidates(category), seed, &used) {
                used.insert(c.key.clone());
                *counts.entry((category, c.stratum.clone())).or_default() += 1;
                cards.push(self.card(format!("c{:02}", cards.len() + 1), category, &c));
            }
        }
        let counts = counts
            .into_iter()
            .map(|((category, stratum), count)| StratumCount {
                category,
                stratum,
                count,
            })
            .collect();
        (TargetFile { seed, cards }, counts)
    }

    fn texts(&self, nodes: &[String], docs: &[String]) -> Vec<String> {
        let node_texts = nodes.iter().filter_map(|k| self.node(k)).map(|n| {
            let mut parts = vec![n.name.as_str()];
            parts.extend(n.aliases.iter().map(String::as_str));
            parts.extend(n.summary.as_deref());
            parts.join(" ")
        });
        let doc_texts = docs
            .iter()
            .filter_map(|k| self.doc(k))
            .map(|d| d.text.clone());
        node_texts.chain(doc_texts).collect()
    }
}

fn category_tag(category: EvalCategory) -> char {
    category.label().as_bytes()[0] as char
}

pub struct TuneService;

impl TuneService {
    pub async fn sample(db: &Path, seed: u64, out: &Path) -> Result<Vec<StratumCount>, TuneError> {
        let (targets, counts) = Corpus::load(db).await?.targets(seed);
        let yaml = yaml_serde::to_string(&targets).map_err(yaml_err)?;
        write_guarded(out, yaml.as_bytes())?;
        Ok(counts)
    }

    pub fn check(
        queries: &EvalFile,
        targets: &TargetFile,
        corpus: &Corpus,
    ) -> Result<Vec<Overlap>, TuneError> {
        let cards: HashMap<&str, EvalCategory> = targets
            .cards
            .iter()
            .map(|c| (c.card.as_str(), c.category))
            .collect();
        let expected = resolve(queries, &DocKeys::new(), &corpus.rows)?;
        let mut out = Vec::with_capacity(queries.queries.len());
        for (q, (nodes, docs)) in queries.queries.iter().zip(expected) {
            if cards.get(q.id.as_str()) != Some(&q.category) {
                return Err(TuneError::Unmatched(q.id.clone()));
            }
            let texts = corpus.texts(&nodes, &docs);
            let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
            out.push(Overlap {
                id: q.id.clone(),
                category: q.category,
                shared: shared_terms(&q.q, &refs),
            });
        }
        Ok(out)
    }

    pub fn start_review(queries: &EvalFile, out: &Path) -> Result<(), TuneError> {
        if out.exists() {
            return Err(TuneError::Io {
                path: out.to_path_buf(),
                source: std::io::ErrorKind::AlreadyExists.into(),
            });
        }
        let rows = queries
            .queries
            .iter()
            .map(|q| ReviewRow {
                id: q.id.clone(),
                category: q.category,
                status: ReviewStatus::Pending,
            })
            .collect();
        let yaml = yaml_serde::to_string(&ReviewFile { rows }).map_err(yaml_err)?;
        write_guarded(out, yaml.as_bytes())
    }

    pub fn finalize(
        draft: &EvalFile,
        review: &ReviewFile,
        targets: &TargetFile,
        corpus: &Corpus,
        queries_out: &Path,
        log: &Path,
        date: &str,
    ) -> Result<FinalizeSummary, TuneError> {
        let pending = review
            .rows
            .iter()
            .filter(|r| r.status == ReviewStatus::Pending)
            .count();
        if pending > 0 {
            return Err(TuneError::Pending(pending));
        }
        let status: HashMap<&str, &ReviewRow> =
            review.rows.iter().map(|r| (r.id.as_str(), r)).collect();
        let mut kept = Vec::new();
        for q in &draft.queries {
            match status.get(q.id.as_str()) {
                Some(r) if r.category == q.category => {
                    if matches!(r.status, ReviewStatus::Ok | ReviewStatus::Edited) {
                        kept.push(q.clone());
                    }
                }
                _ => return Err(TuneError::Unmatched(q.id.clone())),
            }
        }
        let kept = EvalFile { queries: kept };
        if let Some((id, what)) = kept.check().into_iter().next() {
            return Err(EvalError::Query { id, what }.into());
        }
        let violations: Vec<String> = Self::check(&kept, targets, corpus)?
            .into_iter()
            .filter(Overlap::violation)
            .map(|o| o.id)
            .collect();
        if !violations.is_empty() {
            return Err(TuneError::Overlap(violations));
        }
        let count = |s| review.rows.iter().filter(|r| r.status == s).count();
        let mut kept_per_category = BTreeMap::new();
        for q in &kept.queries {
            *kept_per_category.entry(q.category).or_default() += 1;
        }
        let summary = FinalizeSummary {
            reviewed: review.rows.len(),
            ok: count(ReviewStatus::Ok),
            edited: count(ReviewStatus::Edited),
            rejected: count(ReviewStatus::Rejected),
            kept: kept.queries.len(),
            kept_per_category,
        };
        let yaml = yaml_serde::to_string(&kept).map_err(yaml_err)?;
        write_guarded(queries_out, yaml.as_bytes())?;
        let mut history = match std::fs::read(log) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(io_err(log)(e)),
        };
        history.extend_from_slice(summary.log_line(date).as_bytes());
        write_guarded(log, &history)?;
        Ok(summary)
    }
}

impl FinalizeSummary {
    pub fn log_line(&self, date: &str) -> String {
        let per: Vec<String> = LOG_ORDER
            .iter()
            .map(|c| {
                let n = self.kept_per_category.get(c).copied().unwrap_or(0);
                format!("{}:{n}", category_tag(*c))
            })
            .collect();
        format!(
            "{date} reviewed={} ok={} edited={} rejected={} kept={} per_category={}\n",
            self.reviewed,
            self.ok,
            self.edited,
            self.rejected,
            self.kept,
            per.join(",")
        )
    }
}

fn yaml_err(e: yaml_serde::Error) -> TuneError {
    TuneError::Io {
        path: PathBuf::new(),
        source: std::io::Error::other(e.to_string()),
    }
}

pub struct Case {
    pub id: String,
    pub category: EvalCategory,
    pub lang: String,
    nodes: Vec<String>,
    docs: Vec<String>,
    prepared: Prepared,
    as_of_ms: i64,
}

impl From<&Params> for ParamSet {
    fn from(p: &Params) -> Self {
        Self {
            w_fts: p.w_fts,
            w_graph: p.w_graph,
            w_recency: p.w_recency,
            half_life_days: p.half_life_days,
            floor: p.floor,
            hop_decay: p.hop_decay,
            seed_top: p.seed_top,
        }
    }
}

impl From<Rule> for SweepRule {
    fn from(rule: Rule) -> Self {
        match rule {
            Rule::HoldoutGain => Self::HoldoutGain,
            Rule::BootstrapLower => Self::BootstrapLower,
            Rule::CategoryGuard => Self::CategoryGuard,
            Rule::MixedNoLoss => Self::MixedNoLoss,
        }
    }
}

fn metric_set(result: &QueryResult) -> MetricSet {
    let m = query_metrics(result);
    [
        m.nodes.map(|s| s.recall),
        m.docs.map(|s| s.recall),
        m.nodes.map(|s| s.mrr),
        m.docs.map(|s| s.mrr),
    ]
}

fn objective(metrics: &Metrics) -> f64 {
    let present: Vec<f64> = [
        metrics.node_r10,
        metrics.doc_r10,
        metrics.node_mrr,
        metrics.doc_mrr,
    ]
    .into_iter()
    .flatten()
    .collect();
    if present.is_empty() {
        0.0
    } else {
        present.iter().sum::<f64>() / present.len() as f64
    }
}

fn j(results: &[QueryResult]) -> f64 {
    objective(&aggregate(results).0)
}

fn part(results: &[QueryResult], train: &HashSet<&str>, want_train: bool) -> Vec<QueryResult> {
    let keep = |r: &&QueryResult| train.contains(r.id.as_str()) == want_train;
    results.iter().filter(keep).cloned().collect()
}

fn j_set(results: &[QueryResult], train: &HashSet<&str>) -> JSet {
    JSet {
        train: j(&part(results, train, true)),
        holdout: j(&part(results, train, false)),
        all: j(results),
    }
}

fn win_loss(pairs: &[&QueryPair]) -> WinLoss {
    let mut out = WinLoss::default();
    for p in pairs {
        match j_q(&p.candidate) - j_q(&p.default) {
            d if d > 1e-9 => out.wins += 1,
            d if d < -1e-9 => out.losses += 1,
            _ => out.ties += 1,
        }
    }
    out
}

fn changes<K: Ord + Clone>(
    before: &BTreeMap<K, Metrics>,
    after: &BTreeMap<K, Metrics>,
) -> BTreeMap<K, Change<Metrics>> {
    before
        .iter()
        .filter_map(|(k, b)| {
            let a = after.get(k)?;
            Some((
                k.clone(),
                Change {
                    before: b.clone(),
                    after: a.clone(),
                },
            ))
        })
        .collect()
}

impl TuneService {
    pub async fn prepare(
        eval: &EvalService,
        file: &EvalFile,
        keys: &DocKeys,
        as_of_ms: i64,
    ) -> Result<Vec<Case>, TuneError> {
        if let Some((id, what)) = file.check().into_iter().next() {
            return Err(EvalError::Query { id, what }.into());
        }
        let snapshot = eval.storage.recall_snapshot().await?;
        let expected = resolve(file, keys, &snapshot)?;
        let mut cases = Vec::with_capacity(file.queries.len());
        for (q, (nodes, docs)) in file.queries.iter().zip(expected) {
            let input = RecallInput {
                query: q.q.clone(),
                focus: Vec::new(),
                max_chars: None,
            };
            let prepared = eval
                .recall
                .prepare_at(&input)
                .await
                .map_err(EvalError::from)?;
            cases.push(Case {
                id: q.id.clone(),
                category: q.category,
                lang: q.lang.clone(),
                nodes,
                docs,
                prepared,
                as_of_ms,
            });
        }
        Ok(cases)
    }

    pub fn ranks(cases: &[Case], params: &Params) -> Vec<QueryResult> {
        Self::ranks_of(cases.iter(), params)
    }

    fn ranks_of<'a>(cases: impl Iterator<Item = &'a Case>, params: &Params) -> Vec<QueryResult> {
        cases
            .map(|c| {
                let p = &c.prepared;
                let ranked = rank(
                    &p.ix,
                    &p.pins,
                    &p.focus,
                    &p.fts,
                    p.vector.as_ref(),
                    c.as_of_ms,
                    params,
                );
                let nodes: Vec<String> = ranked
                    .nodes
                    .iter()
                    .take(MAX_OUT_NODES)
                    .map(|(n, _)| format!("n:{}", p.ix.nodes[*n as usize].handle_key))
                    .collect();
                let docs: Vec<String> = ranked
                    .docs
                    .iter()
                    .take(MAX_OUT_DOCS)
                    .map(|(d, _)| format!("d:{}", p.ix.docs[*d as usize].doc.handle_key))
                    .collect();
                QueryResult {
                    id: c.id.clone(),
                    category: c.category,
                    lang: c.lang.clone(),
                    node_ranks: rank_positions(&c.nodes, nodes.iter().map(String::as_str)),
                    doc_ranks: rank_positions(&c.docs, docs.iter().map(String::as_str)),
                    output: None,
                }
            })
            .collect()
    }
}

impl TuneService {
    pub fn sweep(cases: &[Case], split_seed: u64, as_of_ms: i64) -> Result<SweepReport, TuneError> {
        if cases.is_empty() {
            return Err(TuneError::NoQueries);
        }
        let items: Vec<(&str, &str)> = cases
            .iter()
            .map(|c| (c.id.as_str(), c.category.label()))
            .collect();
        let split = Split::new(&items, split_seed);
        let train_ids: HashSet<&str> = split.train.iter().map(String::as_str).collect();
        let train: Vec<&Case> = cases
            .iter()
            .filter(|c| train_ids.contains(c.id.as_str()))
            .collect();

        let default = Params::DEFAULT;
        let candidate =
            coordinate_ascent(default, |p| j(&Self::ranks_of(train.iter().copied(), p)));
        let base = Self::ranks(cases, &default);
        let cand = Self::ranks(cases, &candidate);
        let pairs: Vec<QueryPair> = base
            .iter()
            .zip(&cand)
            .map(|(b, c)| QueryPair {
                category: b.category.label().to_owned(),
                holdout: !train_ids.contains(b.id.as_str()),
                default: metric_set(b),
                candidate: metric_set(c),
            })
            .collect();
        let Decision { accepted, failed } = decide(&pairs);
        let selected = if accepted {
            parsimony(candidate, default, |p| j(&Self::ranks(cases, p)))
        } else {
            default
        };
        let fin = Self::ranks(cases, &selected);

        let deltas: Vec<f64> = pairs
            .iter()
            .map(|p| j_q(&p.candidate) - j_q(&p.default))
            .collect();
        let mut by_cat: BTreeMap<EvalCategory, Vec<&QueryPair>> = BTreeMap::new();
        for (case, pair) in cases.iter().zip(&pairs) {
            by_cat.entry(case.category).or_default().push(pair);
        }
        let (before_all, before_cat, before_lang) = aggregate(&base);
        let (after_all, after_cat, after_lang) = aggregate(&fin);
        Ok(SweepReport {
            v: SWEEP_VERSION,
            as_of_ms,
            split_seed,
            train_queries: split.train.len() as u32,
            holdout_queries: split.holdout.len() as u32,
            default: (&default).into(),
            candidate: (&candidate).into(),
            selected: (&selected).into(),
            accepted,
            failed: failed.into_iter().map(Into::into).collect(),
            j: Change {
                before: j_set(&base, &train_ids),
                after: j_set(&fin, &train_ids),
            },
            candidate_j: j_set(&cand, &train_ids),
            bootstrap_lower: bootstrap_lower(&deltas, RESAMPLES, BOOTSTRAP_SEED),
            overall: Change {
                before: before_all,
                after: after_all,
            },
            by_category: changes(&before_cat, &after_cat),
            by_lang: changes(&before_lang, &after_lang),
            win_loss: win_loss(&pairs.iter().collect::<Vec<_>>()),
            win_loss_by_category: by_cat.into_iter().map(|(k, v)| (k, win_loss(&v))).collect(),
        })
    }

    pub fn write_sweep(report: &SweepReport, dir: &Path, date: &str) -> Result<PathBuf, TuneError> {
        if date.is_empty() || !date.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
            return Err(TuneError::BadDate);
        }
        let mut bytes = serde_json::to_vec_pretty(report)
            .map_err(|e| io_err(dir)(std::io::Error::other(e.to_string())))?;
        bytes.push(b'\n');
        let path = dir.join(format!("sweep-{date}.json"));
        write_guarded(&path, &bytes)?;
        Ok(path)
    }
}

impl TuneService {
    pub async fn sweep_snapshot(
        db: &Path,
        engine: Arc<EmbeddingEngine>,
        file: &EvalFile,
        split_seed: u64,
        as_of_ms: i64,
    ) -> Result<SweepReport, TuneError> {
        let tmp = private_tempdir().map_err(io_err(db))?;
        let storage = SqliteStorage::snapshot(db, &tmp.path().join("eval.db")).await?;
        let storage = Arc::new(storage);
        let shared: Arc<dyn Storage> = storage.clone();
        let outcome = async {
            let eval = EvalService::open(shared, Some(engine)).await?;
            let cases = Self::prepare(&eval, file, &DocKeys::new(), as_of_ms).await?;
            Self::sweep(&cases, split_seed, as_of_ms)
        }
        .await;
        storage.close().await;
        outcome
    }
}
