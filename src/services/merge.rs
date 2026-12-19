use std::time::Instant;

use uuid::Uuid;

use super::forget::apply_failure;
use super::memory::{MemoryService, ServiceError};
use super::read::invalid;
use crate::domain::change::NodeMerge;
use crate::domain::{Change, ErrorCode, HandleKind, Issue, NodeType, handle_key, parse_handle};
use crate::schemas::{
    MERGE_V, MergeDone, MergeNode, MergePair, MergePreview, MergeRequest, MergeResponse,
};
use crate::storage::{NodeRef, StorageError, WriteTx};
use crate::sync::Applier;

fn node_key_of(given: &str, path: &str) -> Result<String, ServiceError> {
    match parse_handle(given).map_err(|i| invalid(path, i))? {
        (HandleKind::Node, key) => Ok(key),
        _ => Err(invalid(
            path,
            Issue::new(ErrorCode::InvalidHandle, "merge takes node handles (n:…)"),
        )),
    }
}

async fn node_row(tx: &mut dyn WriteTx, id: Uuid) -> Result<NodeRef, StorageError> {
    tx.nodes_by_prefix(&handle_key(&id))
        .await?
        .into_iter()
        .find(|n| n.id == id)
        .ok_or(StorageError::Corrupt("missing node"))
}

struct Heads {
    survivor: NodeRef,
    loser: NodeRef,
    loser_members: Vec<Uuid>,
}

impl MemoryService {
    async fn merge_node(&self, row: &NodeRef) -> Result<MergeNode, StorageError> {
        Ok(MergeNode {
            handle: self.node_handle(row).await?,
            name: row.name.clone(),
            node_type: row.node_type,
        })
    }

    async fn node_handle(&self, row: &NodeRef) -> Result<String, StorageError> {
        self.storage
            .shortest_handles(HandleKind::Node, std::slice::from_ref(&row.handle_key))
            .await?
            .into_iter()
            .next()
            .ok_or(StorageError::Corrupt("missing handle"))
    }

    async fn heads(tx: &mut dyn WriteTx, a: Uuid, b: Uuid) -> Result<Heads, ServiceError> {
        let (comp_a, comp_b) = {
            let mut applier = Applier::new(&mut *tx);
            let comp_a = applier.component(a).await.map_err(apply_failure)?;
            (comp_a, applier.component(b).await.map_err(apply_failure)?)
        };
        let (Some(ha), Some(hb)) = (comp_a.first(), comp_b.first()) else {
            return Err(StorageError::Corrupt("empty component").into());
        };
        let ordered = tx.member_rows(&[ha.id, hb.id]).await?;
        let (first, second) = match ordered.as_slice() {
            [f, s] => (f.id, s.id),
            _ => return Err(StorageError::Corrupt("merge heads").into()),
        };
        let loser_comp = if second == ha.id { comp_a } else { comp_b };
        Ok(Heads {
            survivor: node_row(tx, first).await?,
            loser: node_row(tx, second).await?,
            loser_members: loser_comp.into_iter().map(|r| r.id).collect(),
        })
    }

    async fn merge_preview(
        &self,
        tx: &mut dyn WriteTx,
        h: &Heads,
    ) -> Result<MergePreview, ServiceError> {
        let card = self
            .storage
            .node_card(h.loser.id)
            .await?
            .ok_or(StorageError::Corrupt("missing card"))?;
        let self_links = card
            .edges
            .iter()
            .filter(|e| e.other.id == h.survivor.id)
            .count() as u32;
        let mut attachments = 0;
        for m in &h.loser_members {
            attachments += tx.attachment_blobs(*m).await?.len() as u32;
        }
        Ok(MergePreview {
            v: MERGE_V,
            pair: MergePair {
                survivor: h.survivor.id,
                loser: h.loser.id,
            },
            survivor: self.merge_node(&h.survivor).await?,
            loser: self.merge_node(&h.loser).await?,
            aliases: card.aliases.len() as u32 + 1,
            links: card.edges.len() as u32 - self_links,
            documents: card.docs.len() as u32,
            attachments,
            self_links,
        })
    }
}

impl MemoryService {
    pub async fn merge(&self, req: MergeRequest) -> Result<MergeResponse, ServiceError> {
        let started = Instant::now();
        if req.v != MERGE_V {
            return Err(invalid(
                "v",
                Issue::new(ErrorCode::Unsupported, "unsupported merge version"),
            ));
        }
        let key_a = node_key_of(&req.a, "a")?;
        let key_b = node_key_of(&req.b, "b")?;
        let row_a = self.node_target(&req.a, &key_a).await?;
        let row_b = self.node_target(&req.b, &key_b).await?;
        if key_a == key_b {
            return Err(invalid(
                "b",
                Issue::new(ErrorCode::SameNode, "both handles name the same node"),
            ));
        }
        let mut tx = self.storage.begin_write().await?;
        let a = tx.resolve_node(row_a.id).await?;
        let b = tx.resolve_node(row_b.id).await?;
        if a == b {
            let row = node_row(tx.as_mut(), a).await?;
            return Ok(MergeResponse::Already(MergeDone {
                v: MERGE_V,
                survivor: self.node_handle(&row).await?,
            }));
        }
        for (id, path) in [(a, "a"), (b, "b")] {
            let is_self = tx
                .node_key(id)
                .await?
                .is_some_and(|k| k.node_type == NodeType::Self_);
            if is_self {
                return Err(invalid(
                    path,
                    Issue::new(ErrorCode::NotMergeable, "the Self node cannot be merged"),
                ));
            }
        }
        let heads = Self::heads(tx.as_mut(), a, b).await?;
        let preview = self.merge_preview(tx.as_mut(), &heads).await?;
        let Some(confirm) = req.confirm else {
            return Ok(MergeResponse::Preview(preview));
        };
        if confirm != preview.pair {
            return Err(invalid(
                "confirm",
                Issue::new(
                    ErrorCode::Changed,
                    "changed since the preview; run merge again",
                ),
            ));
        }
        let change = Change::NodeMerge(
            heads.loser.id,
            NodeMerge {
                v: MERGE_V,
                survivor_id: heads.survivor.id,
            },
        );
        let hlc = self.record(tx.as_mut(), change).await?;
        Applier::new(tx.as_mut())
            .regroup_from(heads.loser.id, hlc.ms as i64)
            .await
            .map_err(apply_failure)?;
        tx.commit().await?;
        tracing::info!(
            members = heads.loser_members.len() + 1,
            edges = preview.links + preview.self_links,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "merge"
        );
        Ok(MergeResponse::Done(MergeDone {
            v: MERGE_V,
            survivor: preview.survivor.handle,
        }))
    }
}
