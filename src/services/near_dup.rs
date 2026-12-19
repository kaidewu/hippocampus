use std::collections::HashSet;

use uuid::Uuid;

use super::memory::MemoryService;
use super::remember::{Plan, Resolution};
use crate::domain::HandleKind;
use crate::recall::EmbedKind;
use crate::recall::chunk::node_text;
use crate::recall::vectors::NEAR_DUP_COSINE;
use crate::schemas::{NodeStatus, PossibleDuplicate};

pub const NEAR_DUP_SCAN: usize = 10;
pub const NEAR_DUP_SHOWN: usize = 3;

impl MemoryService {
    pub(super) async fn near_duplicates(
        &self,
        plan: &Plan,
        res: &Resolution,
        statuses: &[NodeStatus],
        handles: &[String],
    ) -> Vec<PossibleDuplicate> {
        let candidates: Vec<usize> = (0..res.nodes.len())
            .filter(|&i| statuses[i] == NodeStatus::New && plan.entities[i].summary.is_some())
            .collect();
        if candidates.is_empty() {
            return Vec::new();
        }
        let texts = candidates
            .iter()
            .map(|&i| {
                let (e, r) = (&plan.entities[i], &res.nodes[i]);
                node_text(r.node_type, &r.name, &e.aliases, e.summary.as_deref())
            })
            .collect();
        let vectors = match self.semantic.embed(EmbedKind::Passage, texts).await {
            Ok(Some(v)) => v,
            Ok(None) => return Vec::new(),
            Err(e) => {
                tracing::warn!(kind = e.kind(), "near-duplicate embedding failed");
                return Vec::new();
            }
        };
        let set = self.semantic.vectors();
        let exclude: HashSet<Uuid> = res.nodes.iter().map(|r| r.id).collect();
        let mut kept = Vec::new();
        'scan: for (&i, v) in candidates.iter().zip(&vectors) {
            for (id, cosine) in set.near_nodes(v, NEAR_DUP_COSINE, &exclude, NEAR_DUP_SCAN) {
                let Ok(Some(card)) = self.storage.node_card(id).await else {
                    continue;
                };
                if card.summary.is_none() {
                    continue;
                }
                kept.push((i, card, cosine));
                if kept.len() == NEAR_DUP_SHOWN {
                    break 'scan;
                }
            }
        }
        let keys: Vec<String> = kept.iter().map(|k| k.1.node.handle_key.clone()).collect();
        let Ok(existing) = self.storage.shortest_handles(HandleKind::Node, &keys).await else {
            return Vec::new();
        };
        kept.into_iter()
            .zip(existing)
            .map(|((i, card, cosine), existing)| PossibleDuplicate {
                handle: handles[i].clone(),
                existing,
                name: card.node.name,
                node_type: card.node.node_type,
                similarity: (cosine * 100.0).floor() as u8,
            })
            .collect()
    }
}
