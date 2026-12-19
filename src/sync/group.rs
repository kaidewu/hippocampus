use uuid::Uuid;

use super::apply::{Applier, ApplyError};
use crate::domain::{RedactTarget, fold};
use crate::storage::MemberRow;

impl Applier<'_> {
    pub(crate) async fn component(&mut self, seed: Uuid) -> Result<Vec<MemberRow>, ApplyError> {
        let mut links = Vec::new();
        for (a, b) in self.tx.merge_links().await? {
            if self.tx.node_exists(a).await? && self.tx.node_exists(b).await? {
                links.push((a, b));
            }
        }
        let mut seen = vec![seed];
        let mut i = 0;
        while i < seen.len() {
            let n = seen[i];
            i += 1;
            let mut next = match self.tx.node_key(n).await? {
                Some(key) => self.tx.group_members(&key).await?,
                None => Vec::new(),
            };
            next.extend(links.iter().filter(|l| l.0 == n).map(|l| l.1));
            next.extend(links.iter().filter(|l| l.1 == n).map(|l| l.0));
            for m in next {
                if !seen.contains(&m) {
                    seen.push(m);
                }
            }
        }
        Ok(self.tx.member_rows(&seen).await?)
    }

    pub(crate) async fn regroup_from(&mut self, seed: Uuid, at_ms: i64) -> Result<(), ApplyError> {
        let rows = self.component(seed).await?;
        let Some(first) = rows.first() else {
            return Ok(());
        };
        let (survivor, own) = (first.id, fold(&first.name));
        let members: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
        self.tx.set_survivor(survivor, &members, at_ms).await?;
        self.refold(&members).await?;
        for row in &rows[1..] {
            let norm = fold(&row.name);
            if norm != own {
                self.tx
                    .upsert_alias(survivor, &row.name, &norm, at_ms)
                    .await?;
            }
        }
        self.report.regrouped += 1;
        Ok(())
    }

    async fn refold(&mut self, members: &[Uuid]) -> Result<(), ApplyError> {
        self.tx.clear_group_state(members).await?;
        for rec in self.tx.group_changes(members).await? {
            self.effect(&rec).await?;
        }
        Ok(())
    }

    pub(crate) async fn redact(
        &mut self,
        id: Uuid,
        target: RedactTarget,
        at_ms: i64,
    ) -> Result<(), ApplyError> {
        let former = self.former_members(id, target).await?;
        let raw_blobs = match target {
            RedactTarget::Conversation => self.tx.conversation_blobs(id).await?,
            _ => Vec::new(),
        };
        self.tx.add_tombstone(id).await?;
        self.tx.request_purge().await?;
        for sha in self.tx.attachment_blobs(id).await? {
            self.kill_blob(&sha).await?;
        }
        for sha in raw_blobs {
            self.kill_blob(&sha).await?;
        }
        if matches!(target, RedactTarget::Node) {
            for edge in self.tx.incident_edges(id).await? {
                self.tx.add_tombstone(edge).await?;
                self.tx.scrub_changes(edge).await?;
            }
        }
        self.tx.scrub_changes(id).await?;
        match target {
            RedactTarget::Node => {
                if self.tx.node_exists(id).await? {
                    self.tx.delete_node(id).await?;
                    let mut covered: Vec<Uuid> = Vec::new();
                    for m in former {
                        if covered.contains(&m) {
                            continue;
                        }
                        covered.extend(self.component(m).await?.into_iter().map(|r| r.id));
                        self.regroup_from(m, at_ms).await?;
                    }
                }
            }
            RedactTarget::Document => self.tx.delete_document(id).await?,
            RedactTarget::Conversation => self.tx.delete_conversation(id).await?,
        }
        self.dropped.push(id);
        self.report.redacted += 1;
        Ok(())
    }

    async fn former_members(
        &mut self,
        id: Uuid,
        target: RedactTarget,
    ) -> Result<Vec<Uuid>, ApplyError> {
        if !matches!(target, RedactTarget::Node) || !self.tx.node_exists(id).await? {
            return Ok(Vec::new());
        }
        let rows = self.component(id).await?;
        Ok(rows
            .into_iter()
            .map(|r| r.id)
            .filter(|m| *m != id)
            .collect())
    }
}
