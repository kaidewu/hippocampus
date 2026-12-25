use std::collections::{BTreeMap, HashSet};

use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::RememberInput;
use crate::domain::types::MAX_QUERY;
use crate::recall::index::doc_date_ms;

pub const REPORT_VERSION: u8 = 2;
const MAX_ID: usize = 64;
const MAX_KEY: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalCategory {
    Paraphrase,
    Spanish,
    Mixed,
    Lexicon,
    Entity,
    Document,
}

impl EvalCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Paraphrase => "paraphrase",
            Self::Spanish => "spanish",
            Self::Mixed => "mixed",
            Self::Lexicon => "lexicon",
            Self::Entity => "entity",
            Self::Document => "document",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum EvalEngine {
    Sqlite,
    Pg,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvalQuery {
    pub id: String,
    pub q: String,
    pub lang: String,
    pub category: EvalCategory,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expect_nodes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expect_docs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvalFile {
    pub queries: Vec<EvalQuery>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorpusEntry {
    pub key: Option<String>,
    pub remember: RememberInput,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorpusFile {
    pub as_of: String,
    pub entries: Vec<CorpusEntry>,
}

fn valid_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

fn valid_key(key: &str) -> bool {
    (1..=MAX_KEY).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_lang(lang: &str) -> bool {
    lang == "mixed" || (lang.len() == 2 && lang.bytes().all(|b| b.is_ascii_lowercase()))
}

fn has_duplicates(items: &[String]) -> bool {
    let mut seen = HashSet::new();
    !items.iter().all(|i| seen.insert(i.as_str()))
}

impl EvalFile {
    pub fn parse(bytes: &[u8]) -> Result<Self, yaml_serde::Error> {
        yaml_serde::from_slice(bytes)
    }

    pub fn check(&self) -> Vec<(String, String)> {
        let mut issues = Vec::new();
        if self.queries.is_empty() {
            issues.push((String::new(), "no queries".to_string()));
        }
        let mut seen = HashSet::new();
        for q in &self.queries {
            let mut bad = |what: &str| issues.push((q.id.clone(), what.to_string()));
            if !valid_id(&q.id) {
                bad("invalid id");
            } else if !seen.insert(q.id.as_str()) {
                bad("duplicate id");
            }
            if q.q.trim().is_empty() {
                bad("empty query");
            } else if q.q.chars().count() > MAX_QUERY {
                bad("query too long");
            }
            if !valid_lang(&q.lang) {
                bad("invalid lang");
            }
            if q.expect_nodes.is_empty() && q.expect_docs.is_empty() {
                bad("no expectations");
            }
            if has_duplicates(&q.expect_nodes) || has_duplicates(&q.expect_docs) {
                bad("duplicate expectation");
            }
        }
        issues
    }
}

impl CorpusFile {
    pub fn parse(bytes: &[u8]) -> Result<Self, yaml_serde::Error> {
        yaml_serde::from_slice(bytes)
    }

    pub fn as_of_ms(&self) -> Option<i64> {
        let ms = doc_date_ms(Some(&self.as_of), i64::MIN);
        (self.as_of.len() == 10 && ms != i64::MIN).then_some(ms)
    }

    pub fn check(&self) -> Vec<(usize, String)> {
        let mut issues = Vec::new();
        let as_of = self.as_of_ms();
        if as_of.is_none() {
            issues.push((0, "invalid as_of".to_string()));
        }
        let mut keys = HashSet::new();
        for (i, entry) in self.entries.iter().enumerate() {
            let n = i + 1;
            let mut bad = |what: &str| issues.push((n, what.to_string()));
            if let Some(key) = &entry.key {
                if !valid_key(key) {
                    bad("invalid key");
                } else if !keys.insert(key.as_str()) {
                    bad("duplicate key");
                }
            }
            if entry.remember.text.is_none() {
                continue;
            }
            if entry.key.is_none() {
                bad("document without key");
            }
            match entry.remember.occurred_at.as_deref() {
                None => bad("document without occurred_at"),
                Some(at) => match doc_date_ms(Some(at), i64::MIN) {
                    i64::MIN => bad("invalid occurred_at"),
                    ms if as_of.is_some_and(|a| ms > a) => bad("occurred_at after as_of"),
                    _ => {}
                },
            }
        }
        issues
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvalCounts {
    pub nodes: u32,
    pub documents: u32,
    pub queries: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Metrics {
    pub queries: u32,
    pub node_r10: Option<f64>,
    pub doc_r10: Option<f64>,
    pub node_mrr: Option<f64>,
    pub doc_mrr: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OutputMetrics>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueryOutput {
    pub visible: u32,
    pub detail: u32,
    pub chars: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputMetrics {
    pub targets: u32,
    pub visible: u32,
    pub detail: u32,
    pub median_chars: u32,
    pub max_chars: u32,
}

impl OutputMetrics {
    pub fn visible_share(&self) -> Option<f64> {
        (self.targets > 0).then(|| f64::from(self.visible) / f64::from(self.targets))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueryResult {
    pub id: String,
    pub category: EvalCategory,
    pub lang: String,
    pub node_ranks: Vec<Option<u32>>,
    pub doc_ranks: Vec<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<QueryOutput>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvalReport {
    pub v: u8,
    pub engine: EvalEngine,
    pub queries_sha256: String,
    pub corpus_sha256: Option<String>,
    pub index_version: String,
    pub as_of_ms: i64,
    pub counts: EvalCounts,
    pub overall: Metrics,
    pub by_category: BTreeMap<EvalCategory, Metrics>,
    pub by_lang: BTreeMap<String, Metrics>,
    pub queries: Vec<QueryResult>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct QueryLegs {
    pub id: String,
    pub vector_nodes: Vec<String>,
    pub vector_docs: Vec<String>,
    pub fts_nodes: Vec<String>,
    pub fts_docs: Vec<String>,
}

#[derive(Serialize)]
pub struct ReportWithLegs<'a> {
    #[serde(flatten)]
    pub report: &'a EvalReport,
    #[serde(skip_serializing_if = "<[QueryLegs]>::is_empty")]
    pub legs: &'a [QueryLegs],
}

#[derive(Default, Deserialize)]
pub struct LegsFile {
    #[serde(default)]
    pub legs: Vec<QueryLegs>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Regression {
    pub group: String,
    pub metric: String,
    pub baseline: f64,
    pub current: f64,
}

pub fn content_sha256(bytes: &[u8]) -> String {
    let mut normalized = Vec::with_capacity(bytes.len());
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            continue;
        }
        normalized.push(b);
    }
    Sha256::digest(&normalized)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r#"
queries:
  - id: p1
    q: "noches sin dormir, ¿qué hago? ☕"
    lang: no
    category: paraphrase
    expect_nodes: [Anxiety, n:7kq2m9]
    expect_docs: [insomnia-night]
  - id: m.2
    q: "cena con la yaya"
    lang: mixed
    category: mixed
    expect_docs: [d:abc123]
"#;

    fn file(yaml: &str) -> EvalFile {
        EvalFile::parse(yaml.as_bytes()).unwrap()
    }

    fn one(patch: impl FnOnce(&mut EvalQuery)) -> Vec<(String, String)> {
        let mut f = file(FULL);
        f.queries.truncate(1);
        patch(&mut f.queries[0]);
        f.check()
    }

    fn whats(issues: &[(String, String)]) -> Vec<&str> {
        issues.iter().map(|(_, w)| w.as_str()).collect()
    }

    #[test]
    fn full_file_parses_and_checks() {
        let f = file(FULL);
        assert_eq!(f.queries.len(), 2);
        assert_eq!(f.queries[0].lang, "no");
        assert_eq!(f.queries[0].expect_nodes[1], "n:7kq2m9");
        assert!(f.queries[0].q.contains('¿'));
        assert!(f.check().is_empty());
    }

    #[test]
    fn eval_file_round_trips() {
        let f = file(FULL);
        let text = yaml_serde::to_string(&f).unwrap();
        assert_eq!(file(&text), f);
    }

    #[test]
    fn parse_rejects_unknown_field_category_and_duplicate_key() {
        let bad = [
            "queries:\n  - {id: a, q: x, lang: en, category: entity, expect_nodes: [A], extra: 1}",
            "queries:\n  - {id: a, q: x, lang: en, category: other, expect_nodes: [A]}",
            "queries:\n  - {id: a, q: x, q: y, lang: en, category: entity, expect_nodes: [A]}",
            "queries: []\nextra: 1",
        ];
        for yaml in bad {
            assert!(EvalFile::parse(yaml.as_bytes()).is_err(), "{yaml}");
        }
    }

    #[test]
    fn check_reports_each_query_rule() {
        let long = "x".repeat(MAX_QUERY + 1);
        assert_eq!(whats(&one(|q| q.id = "bad id".into())), ["invalid id"]);
        assert_eq!(whats(&one(|q| q.id = String::new())), ["invalid id"]);
        assert_eq!(whats(&one(|q| q.q = "  ".into())), ["empty query"]);
        assert_eq!(whats(&one(|q| q.q = long)), ["query too long"]);
        for lang in ["12", "EN", "eng", "e", "", "Mixed"] {
            assert_eq!(
                whats(&one(|q| q.lang = lang.into())),
                ["invalid lang"],
                "{lang}"
            );
        }
        let none = one(|q| {
            q.expect_nodes.clear();
            q.expect_docs.clear();
        });
        assert_eq!(whats(&none), ["no expectations"]);
        let dup = one(|q| q.expect_nodes = vec!["A".into(), "A".into()]);
        assert_eq!(whats(&dup), ["duplicate expectation"]);
        let dup = one(|q| q.expect_docs = vec!["k".into(), "k".into()]);
        assert_eq!(whats(&dup), ["duplicate expectation"]);
        assert_eq!(one(|q| q.lang = "mixed".into()), []);
    }

    #[test]
    fn check_reports_duplicate_id_and_empty_file() {
        let mut f = file(FULL);
        f.queries[1].id = "p1".into();
        assert_eq!(f.check(), [("p1".to_string(), "duplicate id".to_string())]);
        assert_eq!(whats(&EvalFile { queries: vec![] }.check()), ["no queries"]);
    }

    fn corpus(yaml: &str) -> CorpusFile {
        CorpusFile::parse(yaml.as_bytes()).unwrap()
    }

    const CORPUS: &str = r#"
as_of: 2026-07-01
entries:
  - key: night-1
    remember:
      text: "Otra noche sin dormir."
      occurred_at: 2026-03-02
      lang: es
      entities:
        - {type: Emotion, name: Anxiety, summary: "Restless worry."}
        - {ref: "n:7kq2m9", type: Person}
  - remember:
      entities: [{type: Place, name: Valdemora, summary: "Invented coastal town."}]
"#;

    #[test]
    fn corpus_parses_remember_input() {
        let c = corpus(CORPUS);
        assert_eq!(c.as_of_ms(), Some(1_782_864_000_000));
        let first = &c.entries[0].remember;
        assert_eq!(first.entities[0].node_type, "Emotion");
        assert_eq!(first.entities[1].reference.as_deref(), Some("n:7kq2m9"));
        assert!(c.entries[1].key.is_none());
        assert!(c.check().is_empty());
    }

    fn corpus_issues(patch: impl FnOnce(&mut CorpusFile)) -> Vec<(usize, String)> {
        let mut c = corpus(CORPUS);
        patch(&mut c);
        c.check()
    }

    #[test]
    fn corpus_check_reports_each_rule() {
        let issue = |n: usize, w: &str| vec![(n, w.to_string())];
        for bad in ["2026-7-1", "2026-07", "2026", "2026-13-01", "soon"] {
            assert_eq!(
                corpus_issues(|c| c.as_of = bad.into()),
                issue(0, "invalid as_of")
            );
        }
        assert_eq!(
            corpus_issues(|c| c.entries[0].key = None),
            issue(1, "document without key")
        );
        assert_eq!(
            corpus_issues(|c| c.entries[0].remember.occurred_at = None),
            issue(1, "document without occurred_at")
        );
        assert_eq!(
            corpus_issues(|c| c.entries[0].remember.occurred_at = Some("2026-07-02".into())),
            issue(1, "occurred_at after as_of")
        );
        assert_eq!(
            corpus_issues(|c| c.entries[0].remember.occurred_at = Some("2027".into())),
            issue(1, "occurred_at after as_of")
        );
        assert_eq!(
            corpus_issues(|c| c.entries[0].remember.occurred_at = Some("2026-07-01".into())),
            []
        );
        assert_eq!(
            corpus_issues(|c| c.entries[0].key = Some("Bad_Key".into())),
            issue(1, "invalid key")
        );
        assert_eq!(
            corpus_issues(|c| c.entries[1].key = Some("night-1".into())),
            issue(2, "duplicate key")
        );
    }

    #[test]
    fn corpus_rejects_unknown_fields() {
        let yaml = "as_of: 2026-07-01\nentries:\n  - {remember: {entities: []}, extra: 1}";
        assert!(CorpusFile::parse(yaml.as_bytes()).is_err());
    }

    #[test]
    fn report_json_round_trips_with_snake_case_categories() {
        let r = QueryResult {
            id: "p1".into(),
            category: EvalCategory::Paraphrase,
            lang: "en".into(),
            node_ranks: vec![Some(1), None],
            doc_ranks: vec![],
            output: None,
        };
        let metrics = Metrics {
            queries: 1,
            node_r10: Some(0.5),
            ..Metrics::default()
        };
        let report = EvalReport {
            v: REPORT_VERSION,
            engine: EvalEngine::Sqlite,
            queries_sha256: content_sha256(b"q"),
            corpus_sha256: None,
            index_version: "t1".into(),
            as_of_ms: 7,
            counts: EvalCounts {
                nodes: 1,
                documents: 2,
                queries: 1,
            },
            overall: metrics.clone(),
            by_category: BTreeMap::from([(EvalCategory::Paraphrase, metrics)]),
            by_lang: BTreeMap::new(),
            queries: vec![r],
        };
        let json = serde_json::to_string(&report).unwrap();
        assert!(json.contains("\"paraphrase\":{"));
        assert!(json.contains("\"engine\":\"sqlite\""));
        assert_eq!(serde_json::from_str::<EvalReport>(&json).unwrap(), report);
        assert!(!json.contains("\"output\""));

        let mut with_output = report;
        with_output.overall.output = Some(OutputMetrics {
            targets: 2,
            visible: 1,
            detail: 1,
            median_chars: 9,
            max_chars: 9,
        });
        with_output.queries[0].output = Some(QueryOutput {
            visible: 1,
            detail: 1,
            chars: 9,
        });
        let json = serde_json::to_string(&with_output).unwrap();
        assert_eq!(
            serde_json::from_str::<EvalReport>(&json).unwrap(),
            with_output
        );
    }

    #[test]
    fn content_sha256_normalizes_crlf_only() {
        assert_eq!(content_sha256(b"a\r\nb\n"), content_sha256(b"a\nb\n"));
        assert_ne!(content_sha256(b"a\rb"), content_sha256(b"a\nb"));
        assert_eq!(
            content_sha256(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
