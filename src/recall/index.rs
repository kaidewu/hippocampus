use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use uuid::Uuid;

use crate::domain::{Author, NodeType};
use crate::recall::score::{HUB_DEGREE, MAX_HOPS, MAX_PINS, PIN_MIN_CHARS};
use crate::storage::{DocRef, NodeRef, SnapshotRows};

const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Debug)]
pub struct IndexDoc {
    pub doc: DocRef,
    pub date_ms: i64,
    pub author: Author,
    pub client: String,
    pub lang: String,
    pub span: (i64, i64),
}

#[derive(Debug)]
pub struct RecallIndex {
    pub generation: u64,
    pub nodes: Vec<NodeRef>,
    by_id: HashMap<Uuid, u32>,
    adj: Vec<Vec<u32>>,
    degree: Vec<u32>,
    norms: Vec<(String, u32)>,
    node_docs: Vec<Vec<u32>>,
    pub docs: Vec<IndexDoc>,
    doc_by_id: HashMap<Uuid, u32>,
    doc_nodes: Vec<Vec<u32>>,
}

pub fn doc_date_ms(occurred_at: Option<&str>, created_at: i64) -> i64 {
    occurred_at
        .and_then(parse_partial_date)
        .unwrap_or(created_at)
}

pub fn doc_date_span(occurred_at: Option<&str>, created_at: i64) -> (i64, i64) {
    occurred_at.and_then(parse_span).unwrap_or_else(|| {
        let day = created_at.div_euclid(DAY_MS) * DAY_MS;
        (day, day + DAY_MS)
    })
}

fn split_date(s: &str) -> Option<(i32, Option<u32>, Option<u32>)> {
    let parts: Vec<&str> = s.split('-').collect();
    let num = |p: &str, len: usize| {
        (p.len() == len && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse::<u32>().ok())
            .flatten()
    };
    let year = num(parts.first()?, 4)? as i32;
    match parts.len() {
        1 => Some((year, None, None)),
        2 => Some((year, Some(num(parts[1], 2)?), None)),
        3 => Some((year, Some(num(parts[1], 2)?), Some(num(parts[2], 2)?))),
        _ => None,
    }
}

fn parse_partial_date(s: &str) -> Option<i64> {
    let (year, month, day) = split_date(s)?;
    let (month, day) = match (month, day) {
        (None, _) => (7, 1),
        (Some(m), None) => (m, 15),
        (Some(m), Some(d)) => (m, d),
    };
    Some(utc_ms(NaiveDate::from_ymd_opt(year, month, day)?))
}

fn parse_span(s: &str) -> Option<(i64, i64)> {
    let (year, month, day) = split_date(s)?;
    let start = NaiveDate::from_ymd_opt(year, month.unwrap_or(1), day.unwrap_or(1))?;
    let end = match (month, day) {
        (None, _) => NaiveDate::from_ymd_opt(year + 1, 1, 1)?,
        (Some(12), None) => NaiveDate::from_ymd_opt(year + 1, 1, 1)?,
        (Some(m), None) => NaiveDate::from_ymd_opt(year, m + 1, 1)?,
        (Some(_), Some(_)) => start.succ_opt()?,
    };
    Some((utc_ms(start), utc_ms(end)))
}

fn utc_ms(d: NaiveDate) -> i64 {
    d.and_time(chrono::NaiveTime::MIN)
        .and_utc()
        .timestamp_millis()
}

fn is_word_char(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

fn contains_delimited(haystack: &str, needle: &str) -> bool {
    let mut from = 0;
    while let Some(off) = haystack[from..].find(needle) {
        let start = from + off;
        let end = start + needle.len();
        let before = haystack[..start].chars().next_back();
        let after = haystack[end..].chars().next();
        if !is_word_char(before) && !is_word_char(after) {
            return true;
        }
        from = start + haystack[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

impl RecallIndex {
    pub fn build(rows: SnapshotRows, generation: u64) -> Self {
        let mut nodes = rows.nodes;
        nodes.sort_by_key(|n| n.id);
        let by_id: HashMap<Uuid, u32> = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id, i as u32))
            .collect();
        let n = nodes.len();

        let mut adj = vec![Vec::new(); n];
        let mut degree = vec![0u32; n];
        for e in &rows.edges {
            let (Some(&a), Some(&b)) = (by_id.get(&e.src), by_id.get(&e.dst)) else {
                continue;
            };
            if a == b {
                continue;
            }
            degree[a as usize] += 1;
            degree[b as usize] += 1;
            adj[a as usize].push(b);
            adj[b as usize].push(a);
        }
        for list in &mut adj {
            list.sort_unstable();
            list.dedup();
        }

        let mut norms: Vec<(String, u32)> = rows
            .norms
            .into_iter()
            .filter(|r| r.norm.chars().count() >= PIN_MIN_CHARS)
            .filter_map(|r| by_id.get(&r.node_id).map(|&i| (r.norm, i)))
            .collect();
        norms.sort_by(|a, b| {
            b.0.chars()
                .count()
                .cmp(&a.0.chars().count())
                .then(a.1.cmp(&b.1))
                .then_with(|| a.0.cmp(&b.0))
        });
        norms.dedup();

        let mut docs: Vec<IndexDoc> = rows
            .docs
            .into_iter()
            .map(|d| IndexDoc {
                date_ms: doc_date_ms(d.occurred_at.as_deref(), d.created_at),
                span: doc_date_span(d.occurred_at.as_deref(), d.created_at),
                author: d.author,
                client: d.client,
                lang: d.lang.as_str().to_owned(),
                doc: d.doc,
            })
            .collect();
        docs.sort_by_key(|d| d.doc.id);
        let doc_by_id: HashMap<Uuid, u32> = docs
            .iter()
            .enumerate()
            .map(|(i, d)| (d.doc.id, i as u32))
            .collect();

        let mut node_docs = vec![Vec::new(); n];
        let mut doc_nodes = vec![Vec::new(); docs.len()];
        for l in &rows.links {
            let (Some(&ni), Some(&di)) = (by_id.get(&l.node_id), doc_by_id.get(&l.doc_id)) else {
                continue;
            };
            node_docs[ni as usize].push(di);
            doc_nodes[di as usize].push(ni);
        }
        for list in &mut node_docs {
            list.sort_unstable();
            list.dedup();
            list.sort_by(|a, b| {
                let (da, db) = (&docs[*a as usize], &docs[*b as usize]);
                db.date_ms.cmp(&da.date_ms).then(da.doc.id.cmp(&db.doc.id))
            });
        }
        for list in &mut doc_nodes {
            list.sort_unstable();
            list.dedup();
            list.sort_by(|a, b| {
                nodes[*a as usize]
                    .name
                    .cmp(&nodes[*b as usize].name)
                    .then(a.cmp(b))
            });
        }

        Self {
            generation,
            nodes,
            by_id,
            adj,
            degree,
            norms,
            node_docs,
            docs,
            doc_by_id,
            doc_nodes,
        }
    }

    pub fn node_idx(&self, id: Uuid) -> Option<u32> {
        self.by_id.get(&id).copied()
    }

    pub fn doc_idx(&self, id: Uuid) -> Option<u32> {
        self.doc_by_id.get(&id).copied()
    }

    pub fn blocked(&self, n: u32) -> bool {
        self.nodes[n as usize].node_type == NodeType::Self_ || self.degree[n as usize] > HUB_DEGREE
    }

    pub fn pins(&self, folded_query: &str) -> Vec<u32> {
        let mut out = Vec::new();
        for (norm, idx) in &self.norms {
            if out.len() == MAX_PINS {
                break;
            }
            if !out.contains(idx) && contains_delimited(folded_query, norm) {
                out.push(*idx);
            }
        }
        out
    }

    pub fn expand(&self, seeds: &[(u32, f64)], hop_decay: f64) -> HashMap<u32, f64> {
        let mut out: HashMap<u32, f64> = HashMap::new();
        for &(seed, weight) in seeds {
            let mut seen = HashSet::from([seed]);
            let mut frontier = vec![seed];
            let mut value = weight;
            for _ in 0..MAX_HOPS {
                value *= hop_decay;
                let mut next = Vec::new();
                for &u in frontier.iter().filter(|u| !self.blocked(**u)) {
                    for &v in &self.adj[u as usize] {
                        if seen.insert(v) {
                            let slot = out.entry(v).or_insert(0.0);
                            *slot = slot.max(value);
                            next.push(v);
                        }
                    }
                }
                frontier = next;
            }
        }
        out
    }

    pub fn latest_docs(&self, n: u32, k: usize) -> &[u32] {
        let docs = &self.node_docs[n as usize];
        &docs[..k.min(docs.len())]
    }

    pub fn doc_nodes(&self, d: u32) -> &[u32] {
        &self.doc_nodes[d as usize]
    }

    pub fn node_docs(&self, n: u32) -> &[u32] {
        &self.node_docs[n as usize]
    }
}

#[cfg(test)]
pub(crate) mod testkit {
    use super::*;
    use crate::domain::{DocKind, LangTag, fold};
    use crate::storage::{DocLink, EdgePair, NormRow, SnapshotDoc};

    #[derive(Default)]
    pub struct Fx {
        pub rows: SnapshotRows,
    }

    impl Fx {
        pub fn node(&mut self, node_type: NodeType, name: &str) -> Uuid {
            let id = Uuid::from_u128(self.rows.nodes.len() as u128 + 1);
            self.rows.nodes.push(NodeRef {
                id,
                handle_key: format!("k{id}"),
                node_type,
                name: name.to_owned(),
            });
            self.alias(id, &fold(name));
            id
        }

        pub fn person(&mut self, name: &str) -> Uuid {
            self.node(NodeType::Person, name)
        }

        pub fn alias(&mut self, node_id: Uuid, norm: &str) {
            self.rows.norms.push(NormRow {
                node_id,
                norm: norm.to_owned(),
            });
        }

        pub fn edge(&mut self, src: Uuid, dst: Uuid) {
            self.rows.edges.push(EdgePair { src, dst });
        }

        pub fn doc(&mut self, occurred_at: Option<&str>, created_at: i64) -> Uuid {
            let id = Uuid::from_u128(1000 + self.rows.docs.len() as u128);
            self.rows.docs.push(SnapshotDoc {
                doc: DocRef {
                    id,
                    handle_key: format!("d{id}"),
                    kind: DocKind::Journal,
                    date_label: String::new(),
                },
                author: Author::User,
                client: "test".to_owned(),
                lang: LangTag::new("en").unwrap(),
                occurred_at: occurred_at.map(str::to_owned),
                created_at,
            });
            id
        }

        pub fn doc_meta(&mut self, id: Uuid, author: Author, client: &str, lang: &str) {
            let d = self.rows.docs.iter_mut().find(|d| d.doc.id == id).unwrap();
            d.author = author;
            d.client = client.to_owned();
            d.lang = LangTag::new(lang).unwrap();
        }

        pub fn link(&mut self, node_id: Uuid, doc_id: Uuid) {
            self.rows.links.push(DocLink { node_id, doc_id });
        }

        pub fn hub(&mut self, name: &str, degree: usize) -> Uuid {
            let hub = self.person(name);
            for i in 0..degree {
                let leaf = self.person(&format!("{name} leaf {i}"));
                self.edge(hub, leaf);
            }
            hub
        }

        pub fn build(self) -> RecallIndex {
            RecallIndex::build(self.rows, 1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testkit::Fx;
    use super::*;

    fn idx(ix: &RecallIndex, id: Uuid) -> u32 {
        ix.node_idx(id).unwrap()
    }

    fn ms(date: &str) -> i64 {
        parse_partial_date(date).unwrap()
    }

    #[test]
    fn partial_dates_use_period_midpoints() {
        assert_eq!(doc_date_ms(Some("2026"), 5), ms("2026-07-01"));
        assert_eq!(doc_date_ms(Some("2026-09"), 5), ms("2026-09-15"));
        assert_eq!(doc_date_ms(Some("2026-09-03"), 5), 1_788_393_600_000);
        assert_eq!(doc_date_ms(None, 5), 5);
    }

    #[test]
    fn doc_span_partial_dates() {
        let day = 86_400_000;
        assert_eq!(
            doc_date_span(Some("2026"), 5),
            (ms("2026-01-01"), ms("2027-01-01"))
        );
        assert_eq!(
            doc_date_span(Some("2026-12"), 5),
            (ms("2026-12-01"), ms("2027-01-01"))
        );
        assert_eq!(
            doc_date_span(Some("2026-02-28"), 5),
            (ms("2026-02-28"), ms("2026-02-28") + day)
        );
        let created = ms("2026-05-05") + 3_600_000;
        for bad in [Some("2026-13"), None] {
            assert_eq!(
                doc_date_span(bad, created),
                (ms("2026-05-05"), ms("2026-05-05") + day)
            );
        }
    }

    #[test]
    fn bad_dates_fall_back_to_created_at() {
        for bad in [
            "",
            "26",
            "2026-13",
            "2026-02-30",
            "2026-9-3",
            "2026-01-01-01",
            "abcd",
            "+026",
        ] {
            assert_eq!(doc_date_ms(Some(bad), 7), 7, "{bad}");
        }
    }

    #[test]
    fn blocked_is_self_or_degree_over_25() {
        let mut fx = Fx::default();
        let me = fx.node(NodeType::Self_, "Lior Brandt");
        let edge = fx.hub("Edge", 25);
        let over = fx.hub("Over", 26);
        let ix = fx.build();
        assert!(ix.blocked(idx(&ix, me)));
        assert!(!ix.blocked(idx(&ix, edge)));
        assert!(ix.blocked(idx(&ix, over)));
    }

    #[test]
    fn pins_respect_word_boundaries() {
        let mut fx = Fx::default();
        let ana = fx.person("Ana Ruiz");
        fx.alias(ana, "ana");
        let ix = fx.build();
        let ana = idx(&ix, ana);
        assert!(ix.pins("banana split").is_empty());
        assert!(ix.pins("anana").is_empty());
        assert_eq!(ix.pins("met ana's friend"), [ana]);
        assert_eq!(ix.pins("ana"), [ana]);
        assert_eq!(ix.pins("x ana"), [ana]);
    }

    #[test]
    fn pins_handle_punctuated_norms() {
        let mut fx = Fx::default();
        let john = fx.person("St. John");
        let ix = fx.build();
        assert_eq!(ix.pins("saw st. john today"), [idx(&ix, john)]);
        assert!(ix.pins("saw st john today").is_empty());
    }

    #[test]
    fn short_norms_never_pin() {
        let mut fx = Fx::default();
        fx.person("Bo");
        let ix = fx.build();
        assert!(ix.pins("bo bo bo").is_empty());
    }

    #[test]
    fn pins_cap_at_five_longest_first() {
        let mut fx = Fx::default();
        let names = [
            "aaa",
            "bbbb",
            "ccccc",
            "dddddd",
            "eeeeeee",
            "ffffffff",
            "ggggggggg",
        ];
        for n in names {
            fx.person(n);
        }
        let ix = fx.build();
        let q = names.join(" ");
        let pinned: Vec<&str> = ix
            .pins(&q)
            .iter()
            .map(|n| ix.nodes[*n as usize].name.as_str())
            .collect();
        assert_eq!(
            pinned,
            ["ggggggggg", "ffffffff", "eeeeeee", "dddddd", "ccccc"]
        );
    }

    #[test]
    fn pins_dedup_per_node_and_tie_break_by_oldest() {
        let mut fx = Fx::default();
        let first = fx.person("Kai Abe");
        fx.alias(first, "kai abe");
        let second = fx.person("Zed Poe");
        let ix = fx.build();
        let (a, b) = (idx(&ix, first), idx(&ix, second));
        assert_eq!(ix.pins("zed poe and kai abe"), [a, b]);
    }
}

#[cfg(test)]
mod expand_tests {
    use super::testkit::Fx;
    use super::*;
    use crate::recall::score::HOP_DECAY;

    fn chain(fx: &mut Fx, names: &[&str]) -> Vec<Uuid> {
        let ids: Vec<Uuid> = names.iter().map(|n| fx.person(n)).collect();
        for w in ids.windows(2) {
            fx.edge(w[0], w[1]);
        }
        ids
    }

    fn at(ix: &RecallIndex, id: Uuid) -> u32 {
        ix.node_idx(id).unwrap()
    }

    #[test]
    fn expands_two_hops_with_decay() {
        let mut fx = Fx::default();
        let c = chain(&mut fx, &["a", "b", "c", "d"]);
        let ix = fx.build();
        let out = ix.expand(&[(at(&ix, c[0]), 1.0)], HOP_DECAY);
        assert_eq!(out.get(&at(&ix, c[1])), Some(&0.5));
        assert_eq!(out.get(&at(&ix, c[2])), Some(&0.25));
        assert!(!out.contains_key(&at(&ix, c[3])));
        assert!(!out.contains_key(&at(&ix, c[0])));
    }

    #[test]
    fn expansion_uses_the_given_decay() {
        let mut fx = Fx::default();
        let c = chain(&mut fx, &["a", "b", "c"]);
        let ix = fx.build();
        let out = ix.expand(&[(at(&ix, c[0]), 1.0)], 0.25);
        assert_eq!(out.get(&at(&ix, c[1])), Some(&0.25));
        assert_eq!(out.get(&at(&ix, c[2])), Some(&0.0625));
    }

    #[test]
    fn never_passes_through_self() {
        let mut fx = Fx::default();
        let a = fx.person("a");
        let me = fx.node(NodeType::Self_, "Lior Brandt");
        let z = fx.person("z");
        fx.edge(a, me);
        fx.edge(me, z);
        let ix = fx.build();
        let out = ix.expand(&[(at(&ix, a), 1.0)], HOP_DECAY);
        assert_eq!(out.get(&at(&ix, me)), Some(&0.5));
        assert!(!out.contains_key(&at(&ix, z)));
        assert!(ix.expand(&[(at(&ix, me), 1.0)], HOP_DECAY).is_empty());
    }

    fn through_hub(leaves: usize) -> (RecallIndex, Uuid, Uuid, Uuid) {
        let mut fx = Fx::default();
        let a = fx.person("a");
        let hub = fx.hub("hub", leaves);
        let z = fx.person("z");
        fx.edge(a, hub);
        fx.edge(hub, z);
        let ix = fx.build();
        (ix, a, hub, z)
    }

    #[test]
    fn hub_over_25_is_listed_but_not_passed() {
        let (ix, a, hub, z) = through_hub(24);
        let out = ix.expand(&[(at(&ix, a), 1.0)], HOP_DECAY);
        assert_eq!(out.get(&at(&ix, hub)), Some(&0.5));
        assert!(!out.contains_key(&at(&ix, z)));
    }

    #[test]
    fn hub_at_25_is_passed() {
        let (ix, a, _, z) = through_hub(23);
        let out = ix.expand(&[(at(&ix, a), 1.0)], HOP_DECAY);
        assert_eq!(out.get(&at(&ix, z)), Some(&0.25));
    }

    #[test]
    fn blocked_seed_is_not_expanded() {
        let (ix, _, hub, _) = through_hub(24);
        assert!(ix.expand(&[(at(&ix, hub), 1.0)], HOP_DECAY).is_empty());
    }

    #[test]
    fn keeps_max_over_seeds_and_seed_gets_value_from_others() {
        let mut fx = Fx::default();
        let c = chain(&mut fx, &["a", "b", "c"]);
        let ix = fx.build();
        let (a, b, cc) = (at(&ix, c[0]), at(&ix, c[1]), at(&ix, c[2]));
        let out = ix.expand(&[(a, 1.0), (cc, 0.6)], HOP_DECAY);
        assert_eq!(out.get(&b), Some(&0.5));
        assert_eq!(out.get(&cc), Some(&0.25));
        assert_eq!(out.get(&a), Some(&0.15));
    }

    #[test]
    fn build_skips_unknown_ids_and_orders_docs() {
        let mut fx = Fx::default();
        let a = fx.person("zoe");
        let b = fx.person("amy");
        let old = fx.doc(Some("2025-01-01"), 0);
        let new = fx.doc(None, 1_900_000_000_000);
        let mid = fx.doc(Some("2026"), 0);
        for d in [old, new, mid] {
            fx.link(a, d);
            fx.link(b, d);
        }
        fx.link(a, Uuid::from_u128(9));
        fx.edge(a, Uuid::from_u128(9));
        let ix = fx.build();
        let ai = at(&ix, a);
        let order: Vec<Uuid> = ix
            .node_docs(ai)
            .iter()
            .map(|d| ix.docs[*d as usize].doc.id)
            .collect();
        assert_eq!(order, [new, mid, old]);
        assert_eq!(ix.latest_docs(ai, 2).len(), 2);
        assert_eq!(ix.latest_docs(ai, 9).len(), 3);
        let names: Vec<&str> = ix
            .doc_nodes(ix.doc_idx(old).unwrap())
            .iter()
            .map(|n| ix.nodes[*n as usize].name.as_str())
            .collect();
        assert_eq!(names, ["amy", "zoe"]);
        assert!(!ix.blocked(ai));
    }
}
