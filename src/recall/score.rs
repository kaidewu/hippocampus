use std::collections::{HashMap, HashSet};

use crate::recall::filter::SearchFilter;
use crate::recall::index::RecallIndex;

pub const LEG_LIMIT: u32 = 50;
pub const RRF_K: f64 = 60.0;
pub const W_VECTOR: f64 = 1.0;
pub const W_FTS: f64 = 0.3;
pub const SEED_TOP: usize = 5;
pub const MAX_PINS: usize = 5;
pub const PIN_MIN_CHARS: usize = 3;
pub const MAX_HOPS: usize = 2;
pub const HOP_DECAY: f64 = 0.5;
pub const HUB_DEGREE: u32 = 25;
pub const W_REL: f64 = 1.0;
pub const W_GRAPH: f64 = 0.6;
pub const W_RECENCY: f64 = 0.3;
pub const HALF_LIFE_DAYS: f64 = 180.0;
pub const FLOOR: f64 = 0.3;
pub const FOCUS_DOCS: usize = 2;
pub const EPS: f64 = 1e-9;

const DAY_MS: f64 = 86_400_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub w_fts: f64,
    pub w_graph: f64,
    pub w_recency: f64,
    pub half_life_days: f64,
    pub floor: f64,
    pub hop_decay: f64,
    pub seed_top: usize,
}

impl Params {
    pub const DEFAULT: Params = Params {
        w_fts: W_FTS,
        w_graph: W_GRAPH,
        w_recency: W_RECENCY,
        half_life_days: HALF_LIFE_DAYS,
        floor: FLOOR,
        hop_decay: HOP_DECAY,
        seed_top: SEED_TOP,
    };
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ranked {
    pub nodes: Vec<(u32, f64)>,
    pub docs: Vec<(u32, f64)>,
}

#[derive(Clone, Debug, Default)]
pub struct LegHits {
    pub nodes: Vec<u32>,
    pub docs: Vec<u32>,
}

pub fn rrf_norm(rank0: usize) -> f64 {
    (RRF_K + 1.0) / (RRF_K + 1.0 + rank0 as f64)
}

pub fn recency(date_ms: i64, now_ms: i64, p: &Params) -> f64 {
    let age_days = (now_ms - date_ms).max(0) as f64 / DAY_MS;
    0.5f64.powf(age_days / p.half_life_days)
}

pub fn fuse(fts: &[u32], vector: Option<&[u32]>, p: &Params) -> Vec<(u32, f64)> {
    let legs: Vec<(f64, &[u32])> = match vector {
        Some(v) => vec![(W_VECTOR, v), (p.w_fts, fts)],
        None => vec![(1.0, fts)],
    };
    let mut raw: HashMap<u32, f64> = HashMap::new();
    for (w, ids) in &legs {
        let mut seen = HashSet::new();
        for (r, &i) in ids.iter().enumerate() {
            if seen.insert(i) {
                *raw.entry(i).or_default() += w / (RRF_K + 1.0 + r as f64);
            }
        }
    }
    let top: f64 = legs.iter().map(|(w, _)| w / (RRF_K + 1.0)).sum();
    let mut fused: Vec<(u32, f64)> = raw.into_iter().map(|(i, r)| (i, r / top)).collect();
    fused.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    fused
}

fn dedup(ids: impl IntoIterator<Item = u32>) -> Vec<u32> {
    let mut seen = HashSet::new();
    ids.into_iter().filter(|i| seen.insert(*i)).collect()
}

fn keep_above_floor(scored: Vec<(u32, f64)>, exempt: &HashSet<u32>, p: &Params) -> Vec<(u32, f64)> {
    let top = scored.iter().map(|s| s.1).fold(0.0, f64::max);
    scored
        .into_iter()
        .filter(|(i, s)| exempt.contains(i) || s + EPS >= p.floor * top)
        .collect()
}

pub struct Legs<'a> {
    pub seed_fts: &'a LegHits,
    pub seed_vector: Option<&'a LegHits>,
    pub fts: &'a LegHits,
    pub vector: Option<&'a LegHits>,
}

pub fn rank(
    ix: &RecallIndex,
    pins: &[u32],
    focus: &[u32],
    fts: &LegHits,
    vector: Option<&LegHits>,
    now_ms: i64,
    p: &Params,
) -> Ranked {
    let legs = Legs {
        seed_fts: fts,
        seed_vector: vector,
        fts,
        vector,
    };
    rank_filtered(ix, pins, focus, legs, now_ms, p, &SearchFilter::default())
}

pub fn rank_filtered(
    ix: &RecallIndex,
    pins: &[u32],
    focus: &[u32],
    legs: Legs,
    now_ms: i64,
    p: &Params,
    filter: &SearchFilter,
) -> Ranked {
    let seed_nodes = fuse(
        &legs.seed_fts.nodes,
        legs.seed_vector.map(|v| &v.nodes[..]),
        p,
    );
    let fused_nodes = fuse(&legs.fts.nodes, legs.vector.map(|v| &v.nodes[..]), p);
    let fused_docs = fuse(&legs.fts.docs, legs.vector.map(|v| &v.docs[..]), p);
    let node_rel: HashMap<u32, f64> = fused_nodes.iter().copied().collect();
    let doc_rel: HashMap<u32, f64> = fused_docs.iter().copied().collect();
    let forced: HashSet<u32> = pins.iter().chain(focus).copied().collect();

    let mut seeds: HashMap<u32, f64> = HashMap::new();
    for (n, rel) in seed_nodes.iter().take(p.seed_top) {
        seeds.insert(*n, *rel);
    }
    seeds.extend(forced.iter().map(|n| (*n, 1.0)));
    let seed_list: Vec<(u32, f64)> = seeds.iter().map(|(n, w)| (*n, *w)).collect();
    let graph = ix.expand(&seed_list, p.hop_decay);
    let graph_of = |n: u32| graph.get(&n).copied().unwrap_or(0.0);
    let node_value = |n: u32| seeds.get(&n).copied().unwrap_or_else(|| graph_of(n));

    let node_ids = dedup(
        fused_nodes
            .iter()
            .map(|f| f.0)
            .chain(forced.iter().copied())
            .chain(graph.keys().copied()),
    );
    let node_scores: Vec<(u32, f64)> = node_ids
        .into_iter()
        .filter(|n| filter.node_ok(&ix.nodes[*n as usize]))
        .map(|n| {
            let rel = if forced.contains(&n) {
                1.0
            } else {
                node_rel.get(&n).copied().unwrap_or(0.0)
            };
            (n, W_REL * rel + p.w_graph * graph_of(n))
        })
        .collect();

    let focus_docs = dedup(
        focus
            .iter()
            .flat_map(|f| ix.latest_docs(*f, FOCUS_DOCS).iter().copied()),
    );
    let reached = seeds
        .keys()
        .chain(graph.keys())
        .filter(|n| !ix.blocked(**n));
    let doc_ids = dedup(
        fused_docs
            .iter()
            .map(|f| f.0)
            .chain(reached.flat_map(|n| ix.node_docs(*n).iter().copied()))
            .chain(focus_docs.iter().copied()),
    );
    let doc_scores: Vec<(u32, f64)> = doc_ids
        .into_iter()
        .filter(|d| filter.doc_ok(&ix.docs[*d as usize]))
        .map(|d| {
            let graph_doc = ix
                .doc_nodes(d)
                .iter()
                .filter(|n| !ix.blocked(**n))
                .map(|n| node_value(*n))
                .fold(0.0, f64::max);
            let date = ix.docs[d as usize].date_ms;
            let score = W_REL * doc_rel.get(&d).copied().unwrap_or(0.0)
                + p.w_graph * graph_doc
                + p.w_recency * recency(date, now_ms, p);
            (d, score)
        })
        .collect();

    Ranked {
        nodes: order_nodes(ix, keep_above_floor(node_scores, &forced, p), pins, focus),
        docs: order_docs(
            ix,
            keep_above_floor(doc_scores, &focus_docs.iter().copied().collect(), p),
            &focus_docs,
        ),
    }
}

fn order_nodes(
    ix: &RecallIndex,
    kept: Vec<(u32, f64)>,
    pins: &[u32],
    focus: &[u32],
) -> Vec<(u32, f64)> {
    let by_id: HashMap<u32, f64> = kept.iter().copied().collect();
    let first = dedup(pins.iter().chain(focus).copied());
    let first_set: HashSet<u32> = first.iter().copied().collect();
    let mut rest: Vec<(u32, f64)> = kept
        .into_iter()
        .filter(|(n, _)| !first_set.contains(n))
        .collect();
    rest.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| {
                ix.nodes[a.0 as usize]
                    .name
                    .cmp(&ix.nodes[b.0 as usize].name)
            })
            .then(a.0.cmp(&b.0))
    });
    first
        .into_iter()
        .filter_map(|n| by_id.get(&n).map(|s| (n, *s)))
        .chain(rest)
        .collect()
}

fn order_docs(ix: &RecallIndex, kept: Vec<(u32, f64)>, focus_docs: &[u32]) -> Vec<(u32, f64)> {
    let by_id: HashMap<u32, f64> = kept.iter().copied().collect();
    let first_set: HashSet<u32> = focus_docs.iter().copied().collect();
    let mut rest: Vec<(u32, f64)> = kept
        .into_iter()
        .filter(|(d, _)| !first_set.contains(d))
        .collect();
    rest.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then(
                ix.docs[b.0 as usize]
                    .date_ms
                    .cmp(&ix.docs[a.0 as usize].date_ms),
            )
            .then(a.0.cmp(&b.0))
    });
    focus_docs
        .iter()
        .filter_map(|d| by_id.get(d).map(|s| (*d, *s)))
        .chain(rest)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Author, NodeType};
    use crate::recall::index::testkit::Fx;
    use uuid::Uuid;

    const DAY: i64 = 86_400_000;
    const NOW: i64 = 1_800_000_000_000;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn at(ix: &RecallIndex, id: Uuid) -> u32 {
        ix.node_idx(id).unwrap()
    }

    fn node_score(r: &Ranked, n: u32) -> Option<f64> {
        r.nodes.iter().find(|(i, _)| *i == n).map(|(_, s)| *s)
    }

    fn doc_ids(ix: &RecallIndex, r: &Ranked) -> Vec<Uuid> {
        r.docs
            .iter()
            .map(|(d, _)| ix.docs[*d as usize].doc.id)
            .collect()
    }

    #[test]
    fn rrf_norm_top_is_one_and_decays() {
        assert_eq!(rrf_norm(0), 1.0);
        assert!(close(rrf_norm(49), 61.0 / 110.0));
        assert!(rrf_norm(1) < rrf_norm(0));
    }

    #[test]
    fn recency_halves_every_180_days() {
        assert!(close(recency(NOW, NOW, &Params::DEFAULT), 1.0));
        assert!(close(recency(NOW - 180 * DAY, NOW, &Params::DEFAULT), 0.5));
        assert!(close(recency(NOW - 360 * DAY, NOW, &Params::DEFAULT), 0.25));
        assert!(close(recency(NOW + 5 * DAY, NOW, &Params::DEFAULT), 1.0));
    }

    #[test]
    fn floor_keeps_boundary_and_drops_below() {
        let kept = keep_above_floor(
            vec![(0, 1.0), (1, 0.3), (2, 0.29)],
            &HashSet::new(),
            &Params::DEFAULT,
        );
        assert_eq!(kept.iter().map(|k| k.0).collect::<Vec<_>>(), [0, 1]);
    }

    #[test]
    fn floor_exempts_listed_items() {
        let kept = keep_above_floor(
            vec![(0, 1.0), (1, 0.01)],
            &HashSet::from([1]),
            &Params::DEFAULT,
        );
        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn two_hop_neighbour_of_pin_is_cut_by_floor() {
        let mut fx = Fx::default();
        let p = fx.person("pat");
        let b = fx.person("bob");
        let c = fx.person("cat");
        fx.edge(p, b);
        fx.edge(b, c);
        let ix = fx.build();
        let r = rank(
            &ix,
            &[at(&ix, p)],
            &[],
            &LegHits::default(),
            None,
            NOW,
            &Params::DEFAULT,
        );
        assert_eq!(r.nodes[0].0, at(&ix, p));
        assert!(close(r.nodes[0].1, 1.0));
        assert!(close(node_score(&r, at(&ix, b)).unwrap(), 0.3));
        assert_eq!(node_score(&r, at(&ix, c)), None);
    }

    #[test]
    fn nodes_order_pins_then_focus_then_score() {
        let mut fx = Fx::default();
        let ids: Vec<Uuid> = ["ann", "ben", "cy", "dee"]
            .iter()
            .map(|n| fx.person(n))
            .collect();
        let ix = fx.build();
        let i: Vec<u32> = ids.iter().map(|id| at(&ix, *id)).collect();
        let hits = LegHits {
            nodes: vec![i[3], i[2]],
            docs: vec![],
        };
        let r = rank(&ix, &[i[1]], &[i[0]], &hits, None, NOW, &Params::DEFAULT);
        let order: Vec<u32> = r.nodes.iter().map(|n| n.0).collect();
        assert_eq!(order, [i[1], i[0], i[3], i[2]]);
    }

    #[test]
    fn doc_score_matches_formula() {
        let mut fx = Fx::default();
        let p = fx.person("pat");
        let d = fx.doc(None, NOW - 180 * DAY);
        fx.link(p, d);
        let ix = fx.build();
        let hits = LegHits {
            nodes: vec![],
            docs: vec![ix.doc_idx(d).unwrap()],
        };
        let r = rank(&ix, &[at(&ix, p)], &[], &hits, None, NOW, &Params::DEFAULT);
        assert_eq!(r.docs.len(), 1);
        assert!(close(r.docs[0].1, W_REL + W_GRAPH * 1.0 + W_RECENCY * 0.5));
    }

    #[test]
    fn doc_of_expanded_neighbour_gets_decayed_graph() {
        let mut fx = Fx::default();
        let p = fx.person("pat");
        let b = fx.person("bob");
        fx.edge(p, b);
        let d = fx.doc(None, NOW);
        fx.link(b, d);
        let ix = fx.build();
        let r = rank(
            &ix,
            &[at(&ix, p)],
            &[],
            &LegHits::default(),
            None,
            NOW,
            &Params::DEFAULT,
        );
        assert_eq!(r.docs.len(), 1);
        assert!(close(r.docs[0].1, W_GRAPH * 0.5 + W_RECENCY));
    }

    #[test]
    fn doc_linked_only_to_self_gets_no_graph_value() {
        let mut fx = Fx::default();
        let me = fx.node(NodeType::Self_, "Lior Brandt");
        let d = fx.doc(None, NOW);
        fx.link(me, d);
        let ix = fx.build();
        let hits = LegHits {
            nodes: vec![at(&ix, me)],
            docs: vec![ix.doc_idx(d).unwrap()],
        };
        let r = rank(&ix, &[], &[], &hits, None, NOW, &Params::DEFAULT);
        assert!(close(r.docs[0].1, W_REL + W_RECENCY));
    }

    #[test]
    fn hub_documents_are_not_candidates_without_a_lexical_hit() {
        let mut fx = Fx::default();
        let hub = fx.hub("hub", 26);
        let d = fx.doc(None, NOW);
        fx.link(hub, d);
        let ix = fx.build();
        let r = rank(
            &ix,
            &[at(&ix, hub)],
            &[],
            &LegHits::default(),
            None,
            NOW,
            &Params::DEFAULT,
        );
        assert!(r.docs.is_empty());
    }

    #[test]
    fn focus_on_self_does_not_expand_and_pins_latest_two_docs_first() {
        let mut fx = Fx::default();
        let me = fx.node(NodeType::Self_, "Lior Brandt");
        let friend = fx.person("bea");
        fx.edge(me, friend);
        let docs: Vec<Uuid> = [400, 300, 200, 100]
            .iter()
            .map(|age| fx.doc(None, NOW - age * DAY))
            .collect();
        for d in &docs {
            fx.link(me, *d);
        }
        let other = fx.doc(None, NOW);
        let ix = fx.build();
        let hits = LegHits {
            nodes: vec![],
            docs: vec![ix.doc_idx(other).unwrap()],
        };
        let r = rank(&ix, &[], &[at(&ix, me)], &hits, None, NOW, &Params::DEFAULT);
        assert_eq!(r.nodes.len(), 1);
        assert_eq!(node_score(&r, at(&ix, friend)), None);
        assert_eq!(doc_ids(&ix, &r), [docs[3], docs[2], other]);
    }

    #[test]
    fn focus_docs_survive_floor_but_other_low_docs_do_not() {
        let mut fx = Fx::default();
        let me = fx.node(NodeType::Self_, "Lior Brandt");
        let p = fx.person("pat");
        let q = fx.person("quin");
        let r2 = fx.person("rae");
        fx.edge(p, q);
        fx.edge(q, r2);
        let old_focus = fx.doc(None, NOW - 3600 * DAY);
        let weak = fx.doc(None, NOW - 3600 * DAY);
        let top = fx.doc(None, NOW);
        fx.link(me, old_focus);
        fx.link(r2, weak);
        let ix = fx.build();
        let hits = LegHits {
            nodes: vec![],
            docs: vec![ix.doc_idx(top).unwrap()],
        };
        let r = rank(
            &ix,
            &[at(&ix, p)],
            &[at(&ix, me)],
            &hits,
            None,
            NOW,
            &Params::DEFAULT,
        );
        let ids = doc_ids(&ix, &r);
        assert_eq!(ids[0], old_focus);
        assert!(ids.contains(&top));
        assert!(!ids.contains(&weak));
    }

    #[test]
    fn old_doc_loses_to_recent_doc_by_half_life() {
        let mut fx = Fx::default();
        let p = fx.person("pat");
        let fresh = fx.doc(None, NOW);
        let aged = fx.doc(None, NOW - 180 * DAY);
        fx.link(p, fresh);
        fx.link(p, aged);
        let ix = fx.build();
        let r = rank(
            &ix,
            &[at(&ix, p)],
            &[],
            &LegHits::default(),
            None,
            NOW,
            &Params::DEFAULT,
        );
        let (a, b) = (r.docs[0].1, r.docs[1].1);
        assert!(close(a - b, W_RECENCY * 0.5));
        assert_eq!(doc_ids(&ix, &r), [fresh, aged]);
    }

    #[test]
    fn empty_inputs_rank_nothing() {
        let ix = Fx::default().build();
        assert_eq!(
            rank(
                &ix,
                &[],
                &[],
                &LegHits::default(),
                None,
                NOW,
                &Params::DEFAULT
            ),
            Ranked::default()
        );
    }

    #[test]
    fn fusion_constants_are_locked() {
        assert_eq!((W_VECTOR, W_FTS, RRF_K), (1.0, 0.3, 60.0));
    }

    #[test]
    fn fuse_orders_two_legs_with_locked_weights() {
        let (a, b, c) = (1, 2, 3);
        let top = 1.3 / 61.0;
        let f = fuse(&[a, b], Some(&[b, c]), &Params::DEFAULT);
        let ids: Vec<u32> = f.iter().map(|x| x.0).collect();
        assert_eq!(ids, [b, c, a]);
        assert!(close(f[0].1, (0.3 / 62.0 + 1.0 / 61.0) / top));
        assert!(close(f[1].1, (1.0 / 62.0) / top));
        assert!(close(f[2].1, 0.3 / 1.3));
    }

    #[test]
    fn fuse_rank_zero_in_both_legs_is_one() {
        assert!(close(fuse(&[7], Some(&[7]), &Params::DEFAULT)[0].1, 1.0));
        assert!(close(
            fuse(&[], Some(&[7]), &Params::DEFAULT)[0].1,
            1.0 / 1.3
        ));
        assert!(close(
            fuse(&[7], Some(&[]), &Params::DEFAULT)[0].1,
            0.3 / 1.3
        ));
    }

    #[test]
    fn fuse_without_vector_equals_rrf_norm() {
        let f = fuse(&[4, 9, 4, 2], None, &Params::DEFAULT);
        assert_eq!(f.iter().map(|x| x.0).collect::<Vec<_>>(), [4, 9, 2]);
        assert!(close(f[0].1, rrf_norm(0)));
        assert!(close(f[1].1, rrf_norm(1)));
        assert!(close(f[2].1, rrf_norm(3)));
    }

    #[test]
    fn fuse_ties_break_by_index() {
        let f = fuse(&[5], Some(&[3]), &Params::DEFAULT);
        assert_eq!(f.iter().map(|x| x.0).collect::<Vec<_>>(), [3, 5]);
    }

    #[test]
    fn vector_only_node_seeds_its_neighbour() {
        let mut fx = Fx::default();
        let a = fx.person("ann");
        let b = fx.person("ben");
        fx.edge(a, b);
        let ix = fx.build();
        let (ia, ib) = (at(&ix, a), at(&ix, b));
        let vector = LegHits {
            nodes: vec![ia],
            docs: vec![],
        };
        let r = rank(
            &ix,
            &[],
            &[],
            &LegHits::default(),
            Some(&vector),
            NOW,
            &Params::DEFAULT,
        );
        assert!(close(node_score(&r, ia).unwrap(), 1.0 / 1.3));
        assert!(node_score(&r, ib).unwrap() > 0.0);
        let fts_only = rank(
            &ix,
            &[],
            &[],
            &LegHits::default(),
            None,
            NOW,
            &Params::DEFAULT,
        );
        assert!(fts_only.nodes.is_empty());
    }

    #[test]
    fn default_params_equal_the_consts() {
        let d = Params::DEFAULT;
        assert_eq!(
            (d.w_fts, d.w_graph, d.w_recency),
            (W_FTS, W_GRAPH, W_RECENCY)
        );
        assert_eq!((d.half_life_days, d.floor), (HALF_LIFE_DAYS, FLOOR));
        assert_eq!((d.hop_decay, d.seed_top), (HOP_DECAY, SEED_TOP));
    }

    #[test]
    fn zero_recency_weight_flips_doc_order() {
        let mut fx = Fx::default();
        let ann = fx.person("ann");
        let ben = fx.person("ben");
        let fresh = fx.doc(None, NOW);
        let aged = fx.doc(None, NOW - 720 * DAY);
        fx.link(ann, fresh);
        fx.link(ben, aged);
        let ix = fx.build();
        let hits = LegHits {
            nodes: vec![],
            docs: vec![ix.doc_idx(aged).unwrap(), ix.doc_idx(fresh).unwrap()],
        };
        let rank_with = |p: &Params| rank(&ix, &[], &[], &hits, None, NOW, p);
        let no_recency = Params {
            w_recency: 0.0,
            ..Params::DEFAULT
        };
        assert_eq!(doc_ids(&ix, &rank_with(&Params::DEFAULT))[0], fresh);
        assert_eq!(doc_ids(&ix, &rank_with(&no_recency))[0], aged);
    }

    struct Starved {
        ix: RecallIndex,
        seed: u32,
        agent_doc: u32,
        user_doc: u32,
    }

    fn starved() -> Starved {
        let mut fx = Fx::default();
        let s = fx.person("sam");
        let b = fx.node(NodeType::Place, "barn");
        let c = fx.node(NodeType::Place, "cove");
        fx.edge(s, b);
        fx.edge(b, c);
        let agent = fx.doc(None, NOW);
        let user = fx.doc(None, NOW - 3000 * DAY);
        fx.link(c, user);
        fx.doc_meta(agent, Author::Agent, "cli-a", "en");
        let ix = fx.build();
        Starved {
            seed: at(&ix, s),
            agent_doc: ix.doc_idx(agent).unwrap(),
            user_doc: ix.doc_idx(user).unwrap(),
            ix,
        }
    }

    fn user_only() -> SearchFilter {
        SearchFilter {
            author: Some(Author::User),
            ..Default::default()
        }
    }

    fn hits(nodes: Vec<u32>, docs: Vec<u32>) -> LegHits {
        LegHits { nodes, docs }
    }

    #[test]
    fn doc_filter_applies_before_floor() {
        let f = starved();
        let leg = hits(vec![f.seed], vec![f.agent_doc]);
        let plain = rank(&f.ix, &[], &[], &leg, None, NOW, &Params::DEFAULT);
        assert!(plain.docs.iter().all(|(d, _)| *d != f.user_doc));
        let legs = Legs {
            seed_fts: &leg,
            seed_vector: None,
            fts: &leg,
            vector: None,
        };
        let r = rank_filtered(&f.ix, &[], &[], legs, NOW, &Params::DEFAULT, &user_only());
        assert_eq!(r.docs.iter().map(|d| d.0).collect::<Vec<_>>(), [f.user_doc]);
    }

    #[test]
    fn type_filter_keeps_docs() {
        let f = starved();
        let leg = hits(vec![f.seed], vec![f.agent_doc]);
        let none = hits(vec![], vec![f.agent_doc]);
        let plain = rank(&f.ix, &[], &[], &leg, None, NOW, &Params::DEFAULT);
        let legs = Legs {
            seed_fts: &leg,
            seed_vector: None,
            fts: &none,
            vector: None,
        };
        let filter = SearchFilter {
            node_type: Some(NodeType::Brand),
            ..Default::default()
        };
        let r = rank_filtered(&f.ix, &[], &[], legs, NOW, &Params::DEFAULT, &filter);
        assert_eq!(r.docs, plain.docs);
        assert!(r.nodes.is_empty());
    }

    #[test]
    fn seeds_come_from_seed_legs() {
        let f = starved();
        let seeds = hits(vec![f.seed], vec![]);
        let cand = LegHits::default();
        let with_seed = |s: &LegHits| {
            let legs = Legs {
                seed_fts: s,
                seed_vector: None,
                fts: &cand,
                vector: None,
            };
            rank_filtered(
                &f.ix,
                &[],
                &[],
                legs,
                NOW,
                &Params::DEFAULT,
                &SearchFilter::default(),
            )
        };
        let seeded = with_seed(&seeds);
        let bare = with_seed(&LegHits::default());
        assert!(seeded.docs.iter().any(|d| d.0 == f.user_doc));
        assert!(!bare.docs.iter().any(|d| d.0 == f.user_doc));
    }

    #[test]
    fn pin_of_other_type_dropped() {
        let f = starved();
        let none = LegHits::default();
        let legs = Legs {
            seed_fts: &none,
            seed_vector: None,
            fts: &none,
            vector: None,
        };
        let filter = SearchFilter {
            node_type: Some(NodeType::Place),
            ..Default::default()
        };
        let r = rank_filtered(&f.ix, &[f.seed], &[], legs, NOW, &Params::DEFAULT, &filter);
        assert!(!r.nodes.iter().any(|n| n.0 == f.seed));
        assert!(!r.nodes.is_empty());
    }
}
