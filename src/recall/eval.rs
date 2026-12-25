use std::collections::BTreeMap;

use crate::schemas::{EvalCategory, EvalReport, Metrics, OutputMetrics, QueryResult, Regression};

pub const K: u32 = 10;
pub const MAX_DROP: f64 = 0.02;
pub const DROP_EPS: f64 = 1e-9;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Score {
    pub recall: f64,
    pub mrr: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerQuery {
    pub nodes: Option<Score>,
    pub docs: Option<Score>,
}

fn score(ranks: &[Option<u32>]) -> Option<Score> {
    if ranks.is_empty() {
        return None;
    }
    let hits: Vec<u32> = ranks
        .iter()
        .flatten()
        .copied()
        .filter(|&r| r <= K)
        .collect();
    let best = hits.iter().min().map_or(0.0, |&r| 1.0 / f64::from(r));
    Some(Score {
        recall: hits.len() as f64 / ranks.len() as f64,
        mrr: best,
    })
}

pub fn query_metrics(q: &QueryResult) -> PerQuery {
    PerQuery {
        nodes: score(&q.node_ranks),
        docs: score(&q.doc_ranks),
    }
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = values.fold((0.0, 0u32), |(s, n), v| (s + v, n + 1));
    (n > 0).then(|| sum / f64::from(n))
}

fn output_metrics(results: &[&QueryResult]) -> Option<OutputMetrics> {
    let measured: Vec<_> = results
        .iter()
        .filter_map(|q| q.output.as_ref().map(|o| (q, o)))
        .collect();
    let mut chars: Vec<u32> = measured.iter().map(|(_, o)| o.chars).collect();
    chars.sort_unstable();
    let max_chars = *chars.last()?;
    let (low, high) = (chars[(chars.len() - 1) / 2], chars[chars.len() / 2]);
    Some(OutputMetrics {
        targets: measured
            .iter()
            .map(|(q, _)| (q.node_ranks.len() + q.doc_ranks.len()) as u32)
            .sum(),
        visible: measured.iter().map(|(_, o)| o.visible).sum(),
        detail: measured.iter().map(|(_, o)| o.detail).sum(),
        median_chars: low.midpoint(high),
        max_chars,
    })
}

fn group(results: &[&QueryResult]) -> Metrics {
    let per: Vec<PerQuery> = results.iter().map(|q| query_metrics(q)).collect();
    let nodes = || per.iter().filter_map(|p| p.nodes);
    let docs = || per.iter().filter_map(|p| p.docs);
    Metrics {
        queries: per.len() as u32,
        node_r10: mean(nodes().map(|s| s.recall)),
        doc_r10: mean(docs().map(|s| s.recall)),
        node_mrr: mean(nodes().map(|s| s.mrr)),
        doc_mrr: mean(docs().map(|s| s.mrr)),
        output: output_metrics(results),
    }
}

pub fn aggregate(
    results: &[QueryResult],
) -> (
    Metrics,
    BTreeMap<EvalCategory, Metrics>,
    BTreeMap<String, Metrics>,
) {
    let all: Vec<&QueryResult> = results.iter().collect();
    let mut by_category: BTreeMap<EvalCategory, Vec<&QueryResult>> = BTreeMap::new();
    let mut by_lang: BTreeMap<String, Vec<&QueryResult>> = BTreeMap::new();
    for q in results {
        by_category.entry(q.category).or_default().push(q);
        by_lang.entry(q.lang.clone()).or_default().push(q);
    }
    (
        group(&all),
        by_category.iter().map(|(k, v)| (*k, group(v))).collect(),
        by_lang.iter().map(|(k, v)| (k.clone(), group(v))).collect(),
    )
}

fn named(m: &Metrics) -> [(&'static str, Option<f64>); 5] {
    [
        ("node R@10", m.node_r10),
        ("doc R@10", m.doc_r10),
        ("node MRR", m.node_mrr),
        ("doc MRR", m.doc_mrr),
        (
            "visible",
            m.output.as_ref().and_then(OutputMetrics::visible_share),
        ),
    ]
}

fn compare(group: &str, base: &Metrics, cur: &Metrics, out: &mut Vec<Regression>) {
    for ((metric, b), (_, c)) in named(base).into_iter().zip(named(cur)) {
        if let (Some(baseline), Some(current)) = (b, c)
            && baseline - current > MAX_DROP + DROP_EPS
        {
            out.push(Regression {
                group: group.to_string(),
                metric: metric.to_string(),
                baseline,
                current,
            });
        }
    }
}

pub fn regressions(base: &EvalReport, cur: &EvalReport) -> Vec<Regression> {
    let mut out = Vec::new();
    compare("overall", &base.overall, &cur.overall, &mut out);
    for (cat, b) in &base.by_category {
        if let Some(c) = cur.by_category.get(cat) {
            compare(cat.label(), b, c, &mut out);
        }
    }
    for (lang, b) in &base.by_lang {
        if let Some(c) = cur.by_lang.get(lang) {
            compare(&format!("lang {lang}"), b, c, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schemas::{EvalCounts, EvalEngine};

    fn result(
        category: EvalCategory,
        lang: &str,
        nodes: &[Option<u32>],
        docs: &[Option<u32>],
    ) -> QueryResult {
        QueryResult {
            id: "q".into(),
            category,
            lang: lang.into(),
            node_ranks: nodes.to_vec(),
            doc_ranks: docs.to_vec(),
            output: None,
        }
    }

    fn nodes(ranks: &[Option<u32>]) -> Option<Score> {
        query_metrics(&result(EvalCategory::Entity, "en", ranks, &[])).nodes
    }

    fn score_of(recall: f64, mrr: f64) -> Option<Score> {
        Some(Score { recall, mrr })
    }

    #[test]
    fn per_query_recall_and_reciprocal_rank() {
        assert_eq!(nodes(&[Some(1)]), score_of(1.0, 1.0));
        assert_eq!(nodes(&[Some(3), None]), score_of(0.5, 1.0 / 3.0));
        assert_eq!(nodes(&[Some(10)]), score_of(1.0, 0.1));
        assert_eq!(nodes(&[Some(11)]), score_of(0.0, 0.0));
        assert_eq!(nodes(&[Some(12), Some(2)]), score_of(0.5, 0.5));
        assert_eq!(nodes(&[]), None);
    }

    #[test]
    fn missing_expectations_leave_metrics_none() {
        let q = result(EvalCategory::Entity, "en", &[Some(1)], &[]);
        let (overall, _, _) = aggregate(&[q]);
        assert_eq!(overall.node_r10, Some(1.0));
        assert_eq!(overall.doc_r10, None);
        assert_eq!(overall.doc_mrr, None);
    }

    #[test]
    fn groups_average_only_queries_with_the_metric() {
        let rs = [
            result(EvalCategory::Entity, "en", &[Some(1)], &[]),
            result(EvalCategory::Entity, "es", &[None], &[Some(2)]),
            result(EvalCategory::Document, "es", &[], &[Some(1)]),
        ];
        let (overall, by_cat, by_lang) = aggregate(&rs);
        assert_eq!(overall.queries, 3);
        assert_eq!(overall.node_r10, Some(0.5));
        assert_eq!(overall.node_mrr, Some(0.5));
        assert_eq!(overall.doc_r10, Some(1.0));
        assert_eq!(overall.doc_mrr, Some(0.75));
        assert_eq!(by_cat.len(), 2);
        assert_eq!(by_cat[&EvalCategory::Entity].queries, 2);
        assert_eq!(by_cat[&EvalCategory::Entity].doc_mrr, Some(0.5));
        assert_eq!(by_cat[&EvalCategory::Document].node_r10, None);
        assert_eq!(by_lang["en"].node_r10, Some(1.0));
        assert_eq!(by_lang["es"].queries, 2);
        assert_eq!(by_lang["es"].node_r10, Some(0.0));
    }

    fn report(overall: Metrics, spanish: Metrics) -> EvalReport {
        EvalReport {
            v: 1,
            engine: EvalEngine::Sqlite,
            queries_sha256: String::new(),
            corpus_sha256: None,
            index_version: String::new(),
            as_of_ms: 0,
            counts: EvalCounts {
                nodes: 0,
                documents: 0,
                queries: 0,
            },
            overall,
            by_category: BTreeMap::from([(EvalCategory::Spanish, spanish.clone())]),
            by_lang: BTreeMap::from([("es".to_string(), spanish)]),
            queries: vec![],
        }
    }

    fn node_mrr(v: Option<f64>) -> Metrics {
        Metrics {
            queries: 1,
            node_mrr: v,
            ..Metrics::default()
        }
    }

    fn flat(v: f64) -> EvalReport {
        report(node_mrr(Some(v)), node_mrr(Some(v)))
    }

    #[test]
    fn regression_boundary_is_exactly_the_drop() {
        assert!(regressions(&flat(0.85), &flat(0.83)).is_empty());
        assert!(regressions(&flat(0.85), &flat(0.85)).is_empty());
        assert!(regressions(&flat(0.80), &flat(0.95)).is_empty());
        assert_eq!(regressions(&flat(0.85), &flat(0.8299)).len(), 3);
    }

    #[test]
    fn regressions_name_group_and_metric() {
        let base = report(node_mrr(Some(0.9)), node_mrr(Some(0.9)));
        let cur = report(node_mrr(Some(0.9)), node_mrr(Some(0.5)));
        let found = regressions(&base, &cur);
        let groups: Vec<_> = found
            .iter()
            .map(|r| (r.group.as_str(), r.metric.as_str()))
            .collect();
        assert_eq!(groups, [("spanish", "node MRR"), ("lang es", "node MRR")]);
        assert_eq!((found[0].baseline, found[0].current), (0.9, 0.5));
    }

    #[test]
    fn regressions_ignore_none_on_either_side() {
        assert!(regressions(&flat(0.9), &report(node_mrr(None), node_mrr(None))).is_empty());
        assert!(regressions(&report(node_mrr(None), node_mrr(None)), &flat(0.1)).is_empty());
    }

    #[test]
    fn each_of_the_five_metrics_is_compared() {
        let full = |v: f64| Metrics {
            queries: 1,
            node_r10: Some(v),
            doc_r10: Some(v),
            node_mrr: Some(v),
            doc_mrr: Some(v),
            output: Some(shown(100, (v * 100.0) as u32)),
        };
        let found = regressions(&report(full(1.0), full(1.0)), &report(full(0.5), full(1.0)));
        let metrics: Vec<_> = found.iter().map(|r| r.metric.as_str()).collect();
        assert_eq!(
            metrics,
            ["node R@10", "doc R@10", "node MRR", "doc MRR", "visible"]
        );
        assert!(found.iter().all(|r| r.group == "overall"));
    }

    fn shown(targets: u32, visible: u32) -> OutputMetrics {
        OutputMetrics {
            targets,
            visible,
            detail: visible,
            median_chars: 100,
            max_chars: 200,
        }
    }

    fn measured(targets: usize, visible: u32, chars: u32) -> QueryResult {
        QueryResult {
            output: Some(crate::schemas::QueryOutput {
                visible,
                detail: visible,
                chars,
            }),
            ..result(EvalCategory::Entity, "en", &vec![Some(1); targets], &[])
        }
    }

    #[test]
    fn output_shares_are_pooled_and_median_handles_both_parities() {
        let mut rs = vec![measured(1, 1, 10), measured(3, 0, 31), measured(1, 1, 20)];
        let odd = aggregate(&rs).0.output.unwrap();
        assert_eq!((odd.targets, odd.visible, odd.detail), (5, 2, 2));
        assert_eq!((odd.median_chars, odd.max_chars), (20, 31));
        assert_eq!(odd.visible_share(), Some(0.4));
        rs.push(measured(1, 1, 25));
        assert_eq!(aggregate(&rs).0.output.unwrap().median_chars, 22);
        let bare = result(EvalCategory::Entity, "en", &[Some(1)], &[]);
        assert_eq!(aggregate(&[bare]).0.output, None);
    }

    fn with_output(output: Option<OutputMetrics>) -> EvalReport {
        let m = Metrics {
            output,
            ..Metrics::default()
        };
        report(m, Metrics::default())
    }

    #[test]
    fn only_the_visible_share_of_the_output_is_gated() {
        let base = with_output(Some(shown(100, 50)));
        let gate = |o| regressions(&base, &with_output(o));
        assert!(gate(Some(shown(100, 48))).is_empty());
        let found = gate(Some(shown(100, 47)));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].metric, "visible");
        let worse = OutputMetrics {
            detail: 0,
            median_chars: 40_000,
            max_chars: 40_000,
            ..shown(100, 50)
        };
        assert!(gate(Some(worse)).is_empty());
        assert!(gate(None).is_empty());
        assert!(regressions(&with_output(None), &base).is_empty());
    }
}
