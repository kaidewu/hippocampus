use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::domain::fold::fold;
use crate::recall::score::Params;

pub const PREFIX: usize = 5;
pub const MIN_TOKEN: usize = 4;
pub const MIN_GAIN: f64 = 0.01;
pub const MAX_PASSES: usize = 2;
pub const PARSIMONY_TOL: f64 = 0.005;
pub const MAX_CATEGORY_DROP: f64 = 0.10;
pub const RESAMPLES: usize = 2000;
pub const BOOTSTRAP_SEED: u64 = 0x9E37_79B9_7F4A_7C15;
const EPS: f64 = 1e-9;

pub const STOP: &[&str] = &[
    "that", "this", "with", "from", "when", "what", "were", "which", "their", "into", "about",
    "para", "como", "pero", "esta", "este", "esos", "esas", "cuando", "donde", "porque", "sobre",
    "entre", "desde", "hasta", "toda", "todo", "todos", "tengo", "tiene", "hace", "have", "been",
    "then", "than", "them", "they", "there", "these", "those", "your", "yours", "ours", "will",
    "would", "could", "should", "shall", "does", "done", "also", "just", "only", "very", "much",
    "more", "most", "some", "such", "even", "ever", "over", "under", "after", "before", "while",
    "where", "whom", "whose", "being", "having", "doing", "again", "still", "every", "each",
    "other", "another", "because", "between", "during", "through", "against", "without", "within",
    "estoy", "estas", "estan", "estaba", "estar", "tengo", "tienes", "tenia", "tener", "hacer",
    "hago", "haces", "hacia", "ellos", "ellas", "nosotros", "ustedes", "tambien", "tampoco",
    "entonces", "aunque", "mientras", "siempre", "nunca", "ahora", "antes", "despues", "luego",
    "aqui", "alli", "algo", "alguien", "nada", "nadie", "cada", "otro", "otra", "otros", "otras",
    "mucho", "mucha", "muchos", "muchas", "poco", "pocos", "pocas", "estos", "unas", "unos",
    "sido", "sido", "ser", "soy", "eres", "somos", "fue", "fui", "puedo", "puede", "quiero",
    "quiere", "cual", "cuales", "quien", "quienes", "tras", "segun", "sino", "bien", "solo",
];

pub fn content_terms(text: &str) -> BTreeSet<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= MIN_TOKEN && !STOP.contains(t))
        .map(str::to_owned)
        .collect()
}

fn terms_match(a: &str, b: &str) -> bool {
    a == b || a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count() >= PREFIX
}

pub fn shared_terms(query: &str, target_texts: &[&str]) -> usize {
    let targets: BTreeSet<String> = target_texts.iter().flat_map(|t| content_terms(t)).collect();
    content_terms(query)
        .iter()
        .filter(|q| targets.iter().any(|t| terms_match(q, t)))
        .count()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    pub train: Vec<String>,
    pub holdout: Vec<String>,
}

impl Split {
    pub fn new(items: &[(&str, &str)], seed: u64) -> Self {
        let mut by_category: BTreeMap<&str, Vec<[u8; 32]>> = BTreeMap::new();
        let mut ids: BTreeMap<[u8; 32], &str> = BTreeMap::new();
        for (id, category) in items {
            let mut h = Sha256::new();
            h.update(seed.to_be_bytes());
            h.update(id.as_bytes());
            let digest: [u8; 32] = h.finalize().into();
            ids.insert(digest, id);
            by_category.entry(category).or_default().push(digest);
        }
        let (mut train, mut holdout) = (Vec::new(), Vec::new());
        for mut digests in by_category.into_values() {
            digests.sort();
            let cut = (digests.len() * 2).div_ceil(3);
            for (i, d) in digests.iter().enumerate() {
                let bucket = if i < cut { &mut train } else { &mut holdout };
                bucket.push(ids[d].to_owned());
            }
        }
        Split { train, holdout }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Param {
    WFts,
    WGraph,
    WRecency,
    HalfLifeDays,
    Floor,
    HopDecay,
    SeedTop,
}

pub const GRID: [(Param, &[f64]); 7] = [
    (Param::WFts, &[0.15, 0.3, 0.5, 0.75]),
    (Param::WGraph, &[0.3, 0.45, 0.6, 0.8]),
    (Param::WRecency, &[0.1, 0.2, 0.3, 0.45]),
    (Param::HalfLifeDays, &[90.0, 180.0, 365.0, 730.0]),
    (Param::Floor, &[0.2, 0.3, 0.4]),
    (Param::HopDecay, &[0.35, 0.5, 0.65]),
    (Param::SeedTop, &[3.0, 5.0, 8.0]),
];

impl Param {
    pub fn get(self, p: &Params) -> f64 {
        match self {
            Param::WFts => p.w_fts,
            Param::WGraph => p.w_graph,
            Param::WRecency => p.w_recency,
            Param::HalfLifeDays => p.half_life_days,
            Param::Floor => p.floor,
            Param::HopDecay => p.hop_decay,
            Param::SeedTop => p.seed_top as f64,
        }
    }

    pub fn set(self, p: &mut Params, v: f64) {
        match self {
            Param::WFts => p.w_fts = v,
            Param::WGraph => p.w_graph = v,
            Param::WRecency => p.w_recency = v,
            Param::HalfLifeDays => p.half_life_days = v,
            Param::Floor => p.floor = v,
            Param::HopDecay => p.hop_decay = v,
            Param::SeedTop => p.seed_top = v.round() as usize,
        }
    }
}

pub fn coordinate_ascent(start: Params, objective: impl Fn(&Params) -> f64) -> Params {
    let mut current = start;
    for _ in 0..MAX_PASSES {
        let mut changed = false;
        for (param, values) in GRID {
            let base = objective(&current);
            let at = param.get(&current);
            let scored: Vec<(f64, f64)> = values
                .iter()
                .map(|&v| {
                    let mut p = current;
                    param.set(&mut p, v);
                    (v, objective(&p))
                })
                .collect();
            let best = scored.iter().map(|s| s.1).fold(f64::MIN, f64::max);
            if best < base + MIN_GAIN - EPS {
                continue;
            }
            let pick = scored
                .iter()
                .filter(|s| s.1 >= best - MIN_GAIN + EPS)
                .min_by(|a, b| (a.0 - at).abs().total_cmp(&(b.0 - at).abs()))
                .map(|s| s.0);
            if let Some(v) = pick.filter(|v| (v - at).abs() > EPS) {
                param.set(&mut current, v);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    current
}

pub fn parsimony(accepted: Params, default: Params, j_all: impl Fn(&Params) -> f64) -> Params {
    let mut current = accepted;
    for (param, _) in GRID {
        if (param.get(&current) - param.get(&default)).abs() < EPS {
            continue;
        }
        let mut reverted = current;
        param.set(&mut reverted, param.get(&default));
        if j_all(&current) - j_all(&reverted) < PARSIMONY_TOL {
            current = reverted;
        }
    }
    current
}

pub struct XorShift64(u64);

impl XorShift64 {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

pub fn bootstrap_lower(deltas: &[f64], resamples: usize, seed: u64) -> f64 {
    if deltas.is_empty() || resamples == 0 {
        return 0.0;
    }
    let mut rng = XorShift64::new(seed);
    let n = deltas.len();
    let mut means: Vec<f64> = (0..resamples)
        .map(|_| {
            let sum: f64 = (0..n)
                .map(|_| deltas[(rng.next_u64() % n as u64) as usize])
                .sum();
            sum / n as f64
        })
        .collect();
    means.sort_by(f64::total_cmp);
    means[(resamples as f64 * 0.025) as usize]
}

pub const MIXED: &str = "mixed";

pub type MetricSet = [Option<f64>; 4];

#[derive(Clone, Debug, PartialEq)]
pub struct QueryPair {
    pub category: String,
    pub holdout: bool,
    pub default: MetricSet,
    pub candidate: MetricSet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    HoldoutGain,
    BootstrapLower,
    CategoryGuard,
    MixedNoLoss,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub accepted: bool,
    pub failed: Vec<Rule>,
}

pub fn j_q(metrics: &MetricSet) -> f64 {
    let present: Vec<f64> = metrics.iter().flatten().copied().collect();
    if present.is_empty() {
        0.0
    } else {
        present.iter().sum::<f64>() / present.len() as f64
    }
}

fn delta(pair: &QueryPair) -> f64 {
    j_q(&pair.candidate) - j_q(&pair.default)
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0.0, 0usize), |(s, n), v| (s + v, n + 1));
    if n == 0 { 0.0 } else { sum / n as f64 }
}

fn net_losses(pairs: &[&QueryPair]) -> i64 {
    pairs.iter().fold(0, |acc, p| match delta(p) {
        d if d > EPS => acc - 1,
        d if d < -EPS => acc + 1,
        _ => acc,
    })
}

fn metric_drop(pairs: &[&QueryPair], idx: usize) -> f64 {
    let both: Vec<(f64, f64)> = pairs
        .iter()
        .filter_map(|p| Some((p.default[idx]?, p.candidate[idx]?)))
        .collect();
    mean(both.iter().map(|b| b.0)) - mean(both.iter().map(|b| b.1))
}

pub fn decide(pairs: &[QueryPair]) -> Decision {
    let mut failed = Vec::new();
    let holdout: Vec<f64> = pairs.iter().filter(|p| p.holdout).map(delta).collect();
    if mean(holdout.into_iter()) < MIN_GAIN - EPS {
        failed.push(Rule::HoldoutGain);
    }
    let deltas: Vec<f64> = pairs.iter().map(delta).collect();
    if bootstrap_lower(&deltas, RESAMPLES, BOOTSTRAP_SEED) <= 0.0 {
        failed.push(Rule::BootstrapLower);
    }
    let mut by_category: BTreeMap<&str, Vec<&QueryPair>> = BTreeMap::new();
    for p in pairs {
        by_category.entry(&p.category).or_default().push(p);
    }
    let guard_failed = by_category.values().any(|group| {
        net_losses(group) > 1 || (0..4).any(|i| metric_drop(group, i) > MAX_CATEGORY_DROP + EPS)
    });
    if guard_failed {
        failed.push(Rule::CategoryGuard);
    }
    if by_category.get(MIXED).is_some_and(|g| net_losses(g) > 0) {
        failed.push(Rule::MixedNoLoss);
    }
    Decision {
        accepted: failed.is_empty(),
        failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_fold_before_matching() {
        assert_eq!(shared_terms("Ánimo bajo", &["animo estable"]), 1);
    }

    #[test]
    fn stop_words_and_short_tokens_ignored() {
        assert_eq!(shared_terms("which about", &["which about"]), 0);
        assert_eq!(shared_terms("sol luz", &["sol luz"]), 0);
        assert_eq!(shared_terms("casa", &["casa"]), 1);
    }

    #[test]
    fn prefix_five_matches_prefix_four_does_not() {
        assert_eq!(shared_terms("dormir", &["dormia"]), 1);
        assert_eq!(shared_terms("ansiedad", &["ansioso"]), 0);
    }

    fn items(n: usize) -> Vec<(String, String)> {
        (0..n)
            .map(|i| (format!("q{i:02}"), format!("cat{}", i % 3)))
            .collect()
    }

    fn split(items: &[(String, String)], seed: u64) -> Split {
        let refs: Vec<(&str, &str)> = items
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        Split::new(&refs, seed)
    }

    #[test]
    fn split_is_deterministic_and_seed_dependent() {
        let it = items(30);
        assert_eq!(split(&it, 7), split(&it, 7));
        assert_ne!(split(&it, 7).train, split(&it, 8).train);
    }

    #[test]
    fn split_takes_two_thirds_per_category() {
        let s = split(&items(30), 1);
        assert_eq!((s.train.len(), s.holdout.len()), (21, 9));
    }

    #[test]
    fn ascent_ignores_gain_below_min_gain() {
        let obj = |p: &Params| if p.w_fts == 0.5 { 0.509 } else { 0.5 };
        assert_eq!(coordinate_ascent(Params::DEFAULT, obj), Params::DEFAULT);
    }

    #[test]
    fn ascent_takes_real_gain_and_prefers_closest_to_current() {
        let obj = |p: &Params| match p.w_fts {
            0.75 => 0.525,
            0.5 => 0.52,
            _ => 0.5,
        };
        let out = coordinate_ascent(Params::DEFAULT, obj);
        assert_eq!(out.w_fts, 0.5);
        let tie = |p: &Params| {
            if p.w_fts == 0.15 || p.w_fts == 0.5 {
                0.52
            } else {
                0.5
            }
        };
        assert_eq!(coordinate_ascent(Params::DEFAULT, tie).w_fts, 0.15);
    }

    fn pair(category: &str, holdout: bool, d: f64) -> QueryPair {
        QueryPair {
            category: category.into(),
            holdout,
            default: [Some(0.5); 4],
            candidate: [Some(0.5 + d); 4],
        }
    }

    fn gains(n: usize, d: f64) -> Vec<QueryPair> {
        (0..n).map(|i| pair("a", i % 2 == 0, d)).collect()
    }

    #[test]
    fn decide_accepts_clear_gain() {
        let d = decide(&gains(40, 0.1));
        assert!(d.accepted && d.failed.is_empty());
    }

    #[test]
    fn decide_rejects_holdout_gain_only() {
        let mut v: Vec<_> = (0..20).map(|_| pair("a", false, 0.2)).collect();
        v.extend((0..20).map(|_| pair("a", true, 0.0)));
        assert_eq!(decide(&v).failed, vec![Rule::HoldoutGain]);
    }

    #[test]
    fn decide_rejects_bootstrap_only() {
        let mut v: Vec<_> = (0..19).map(|_| pair("a", true, 0.0)).collect();
        v.push(pair("a", true, 0.5));
        assert_eq!(decide(&v).failed, vec![Rule::BootstrapLower]);
    }

    #[test]
    fn decide_rejects_category_guard_only() {
        let mut v = gains(40, 0.1);
        v.extend((0..3).map(|_| pair("b", false, -0.05)));
        assert_eq!(decide(&v).failed, vec![Rule::CategoryGuard]);
    }

    #[test]
    fn decide_rejects_mixed_loss_only() {
        let mut v = gains(40, 0.1);
        v.push(pair(MIXED, false, -0.05));
        v.extend((0..9).map(|_| pair(MIXED, true, 0.0)));
        assert_eq!(decide(&v).failed, vec![Rule::MixedNoLoss]);
    }

    #[test]
    fn bootstrap_is_deterministic() {
        let d = [0.1, -0.05, 0.2, 0.0, 0.15];
        assert_eq!(bootstrap_lower(&d, 500, 3), bootstrap_lower(&d, 500, 3));
        assert!(bootstrap_lower(&[0.1; 10], 500, 3) > 0.0);
    }

    #[test]
    fn parsimony_reverts_no_gain_keeps_real() {
        let mut accepted = Params::DEFAULT;
        accepted.w_fts = 0.5;
        accepted.floor = 0.4;
        let j = |p: &Params| {
            (if p.w_fts == 0.5 { 0.1 } else { 0.0 }) + (if p.floor == 0.4 { 0.001 } else { 0.0 })
        };
        let out = parsimony(accepted, Params::DEFAULT, j);
        assert_eq!(out.w_fts, 0.5);
        assert_eq!(out.floor, Params::DEFAULT.floor);
    }
}
