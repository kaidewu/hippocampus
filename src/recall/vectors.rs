use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use uuid::Uuid;

use crate::recall::embedding::EMBEDDING_DIM;
use crate::storage::{EmbedOwner, OwnerVectors};

pub const NEAR_DUP_COSINE: f32 = 0.9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DocHit {
    pub id: Uuid,
    pub cosine: f32,
    pub start: u32,
    pub end: u32,
}

// ponytail: brute-force dot over every vector per query plus an O(owners) map clone per
// indexer write; ceiling ~100k vectors (~154 MB of f32 + transient clone, ~20 ms per query
// on one core) -> contiguous matrix + SIMD, then sqlite-vec/pgvector or HNSW (post-MVP ANN).
#[derive(Clone, Debug, Default)]
pub struct VectorSet {
    nodes: HashMap<Uuid, Arc<OwnerVectors>>,
    docs: HashMap<Uuid, Arc<OwnerVectors>>,
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn by_score_then_id(a: &(Uuid, f32), b: &(Uuid, f32)) -> std::cmp::Ordering {
    b.1.total_cmp(&a.1).then(a.0.cmp(&b.0))
}

impl VectorSet {
    pub fn from_rows(rows: Vec<OwnerVectors>) -> Self {
        Self::default().apply(rows, &[])
    }

    fn map(&self, owner: EmbedOwner) -> &HashMap<Uuid, Arc<OwnerVectors>> {
        match owner {
            EmbedOwner::Node => &self.nodes,
            EmbedOwner::Document => &self.docs,
        }
    }

    pub fn content_hash(&self, owner: EmbedOwner, id: Uuid) -> Option<&str> {
        self.map(owner).get(&id).map(|o| o.content_hash.as_str())
    }

    pub fn owners(&self, owner: EmbedOwner) -> impl Iterator<Item = Uuid> + '_ {
        self.map(owner).keys().copied()
    }

    pub fn apply(&self, put: Vec<OwnerVectors>, drop: &[Uuid]) -> Self {
        let mut next = self.clone();
        for id in drop {
            next.nodes.remove(id);
            next.docs.remove(id);
        }
        for mut row in put {
            row.chunks.retain(|c| c.vector.len() == EMBEDDING_DIM);
            let map = match row.owner {
                EmbedOwner::Node => &mut next.nodes,
                EmbedOwner::Document => &mut next.docs,
            };
            if row.chunks.is_empty() {
                map.remove(&row.id);
            } else {
                map.insert(row.id, Arc::new(row));
            }
        }
        next
    }

    fn scored_nodes(&self, q: &[f32]) -> Vec<(Uuid, f32)> {
        let best =
            |o: &Arc<OwnerVectors>| o.chunks.iter().map(|c| dot(q, &c.vector)).reduce(f32::max);
        self.nodes
            .iter()
            .filter_map(|(id, o)| best(o).map(|s| (*id, s)))
            .collect()
    }

    pub fn top_nodes(&self, q: &[f32], k: usize) -> Vec<(Uuid, f32)> {
        let mut scored = self.scored_nodes(q);
        scored.sort_by(by_score_then_id);
        scored.truncate(k);
        scored
    }

    pub fn top_docs(&self, q: &[f32], k: usize) -> Vec<DocHit> {
        let mut hits: Vec<DocHit> = self
            .docs
            .iter()
            .filter_map(|(id, o)| {
                o.chunks
                    .iter()
                    .map(|c| (dot(q, &c.vector), c))
                    .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.start.cmp(&a.1.start)))
                    .map(|(cosine, c)| DocHit {
                        id: *id,
                        cosine,
                        start: c.start,
                        end: c.end,
                    })
            })
            .collect();
        hits.sort_by(|a, b| b.cosine.total_cmp(&a.cosine).then(a.id.cmp(&b.id)));
        hits.truncate(k);
        hits
    }

    pub fn near_nodes(
        &self,
        v: &[f32],
        min: f32,
        exclude: &HashSet<Uuid>,
        k: usize,
    ) -> Vec<(Uuid, f32)> {
        let mut scored: Vec<(Uuid, f32)> = self
            .scored_nodes(v)
            .into_iter()
            .filter(|(id, s)| *s >= min && !exclude.contains(id))
            .collect();
        scored.sort_by(by_score_then_id);
        scored.truncate(k);
        scored
    }

    pub fn len(&self) -> (usize, usize) {
        let count = |m: &HashMap<Uuid, Arc<OwnerVectors>>| m.values().map(|o| o.chunks.len()).sum();
        (count(&self.nodes), count(&self.docs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::ChunkVector;

    fn unit(i: usize) -> Vec<f32> {
        let mut v = vec![0.0; EMBEDDING_DIM];
        v[i] = 1.0;
        v
    }

    fn mix(c: f32) -> Vec<f32> {
        let mut v = vec![0.0; EMBEDDING_DIM];
        v[0] = c;
        v[1] = (1.0 - c * c).sqrt();
        v
    }

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn row(owner: EmbedOwner, n: u128, vs: Vec<Vec<f32>>) -> OwnerVectors {
        OwnerVectors {
            owner,
            id: id(n),
            content_hash: format!("h{n}"),
            chunks: vs
                .into_iter()
                .enumerate()
                .map(|(i, vector)| ChunkVector {
                    start: i as u32 * 100,
                    end: i as u32 * 100 + 100,
                    vector,
                })
                .collect(),
        }
    }

    fn node(n: u128, v: Vec<f32>) -> OwnerVectors {
        row(EmbedOwner::Node, n, vec![v])
    }

    #[test]
    fn top_nodes_orders_caps_and_breaks_ties_by_id() {
        let set = VectorSet::from_rows(vec![
            node(3, mix(0.5)),
            node(2, mix(0.9)),
            node(1, mix(0.9)),
            node(4, unit(5)),
        ]);
        let top = set.top_nodes(&unit(0), 3);
        let ids: Vec<Uuid> = top.iter().map(|t| t.0).collect();
        assert_eq!(ids, vec![id(1), id(2), id(3)]);
        assert!((top[0].1 - 0.9).abs() < 1e-6);
    }

    #[test]
    fn top_docs_uses_best_chunk_and_its_span() {
        let strong = row(EmbedOwner::Document, 1, vec![mix(0.2), mix(0.95)]);
        let broad = row(EmbedOwner::Document, 2, vec![mix(0.8); 5]);
        let set = VectorSet::from_rows(vec![broad, strong]);
        let hits = set.top_docs(&unit(0), 10);
        assert_eq!(hits[0].id, id(1));
        assert_eq!((hits[0].start, hits[0].end), (100, 200));
        assert_eq!(hits[1].id, id(2));
        assert_eq!(set.top_docs(&unit(0), 1).len(), 1);
    }

    #[test]
    fn near_nodes_boundary_exclude_and_cap() {
        let set = VectorSet::from_rows(vec![
            node(1, mix(0.9)),
            node(2, mix(0.8999)),
            node(3, mix(0.95)),
            node(4, mix(0.99)),
        ]);
        let q = unit(0);
        let hit = |ex: &[u128], k| -> Vec<Uuid> {
            let ex: HashSet<Uuid> = ex.iter().map(|n| id(*n)).collect();
            set.near_nodes(&q, NEAR_DUP_COSINE, &ex, k)
                .into_iter()
                .map(|t| t.0)
                .collect()
        };
        assert_eq!(hit(&[], 10), vec![id(4), id(3), id(1)]);
        assert_eq!(hit(&[4], 10), vec![id(3), id(1)]);
        assert_eq!(hit(&[], 2), vec![id(4), id(3)]);
    }

    #[test]
    fn apply_is_copy_on_write() {
        let base = Arc::new(VectorSet::from_rows(vec![
            node(1, unit(0)),
            row(EmbedOwner::Document, 2, vec![unit(1)]),
        ]));
        let next = base.apply(vec![node(3, unit(2))], &[id(2)]);
        assert_eq!(base.len(), (1, 1));
        assert_eq!(base.content_hash(EmbedOwner::Document, id(2)), Some("h2"));
        assert_eq!(next.len(), (2, 0));
        assert_eq!(next.content_hash(EmbedOwner::Node, id(3)), Some("h3"));
        let mut owners: Vec<Uuid> = next.owners(EmbedOwner::Node).collect();
        owners.sort();
        assert_eq!(owners, vec![id(1), id(3)]);
        let replaced = next.apply(vec![row(EmbedOwner::Node, 1, vec![unit(3), unit(4)])], &[]);
        assert_eq!(replaced.len(), (3, 0));
        assert_eq!(next.len(), (2, 0));
    }

    #[test]
    fn from_rows_skips_wrong_length_chunks() {
        let bad = row(EmbedOwner::Node, 1, vec![vec![1.0; 3], unit(0)]);
        let all_bad = node(2, vec![1.0; 3]);
        let set = VectorSet::from_rows(vec![bad, all_bad]);
        assert_eq!(set.len(), (1, 0));
        assert_eq!(set.content_hash(EmbedOwner::Node, id(2)), None);
    }
}
