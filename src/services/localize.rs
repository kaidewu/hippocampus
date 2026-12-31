use uuid::Uuid;

use super::memory::{MemoryService, now_ms};
use crate::domain::change::{
    EdgeFields, EdgeSet, NodeAddAlias, NodeFields, NodeSet, PAYLOAD_V, RENAME_V,
};
use crate::domain::validate::{check_name, check_note};
use crate::domain::{Change, ErrorCode, Issue, fold, handle_key};
use crate::schemas::{LocalizeEdit, LocalizeField, LocalizeReport};
use crate::storage::{StorageError, WriteTx};

#[derive(Debug, thiserror::Error)]
pub enum LocalizeError {
    #[error("edit {line}: {what}")]
    Edit { line: usize, what: String },
    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl MemoryService {
    /// Replaces stored names, summaries and notes in one transaction, as ordinary synced changes.
    pub async fn localize(
        &self,
        edits: &[LocalizeEdit],
        dry_run: bool,
    ) -> Result<LocalizeReport, LocalizeError> {
        let mut tx = self.storage.begin_write().await?;
        let mut report = LocalizeReport {
            dry_run,
            ..LocalizeReport::default()
        };
        for (i, edit) in edits.iter().enumerate() {
            let line = i + 1;
            // No summary cap: text imported before the cap existed is longer than it.
            let valid = match edit.field {
                LocalizeField::Name => check_name(&edit.text),
                LocalizeField::Note => check_note(&edit.text),
                LocalizeField::Summary if edit.text.trim().is_empty() => {
                    Err(Issue::new(ErrorCode::Empty, "summary is empty"))
                }
                LocalizeField::Summary => Ok(()),
            };
            if let Err(issue) = valid {
                return Err(LocalizeError::Edit {
                    line,
                    what: issue.message,
                });
            }
            let changed = match edit.field {
                LocalizeField::Name => self.rename(&mut *tx, edit, line, &mut report).await?,
                LocalizeField::Summary => self.resummarize(&mut *tx, edit, line).await?,
                LocalizeField::Note => self.renote(&mut *tx, edit, line).await?,
            };
            if changed {
                report.changed += 1;
            } else {
                report.unchanged += 1;
            }
        }
        if !dry_run {
            tx.commit().await?;
        }
        Ok(report)
    }

    async fn rename(
        &self,
        tx: &mut dyn WriteTx,
        edit: &LocalizeEdit,
        line: usize,
        report: &mut LocalizeReport,
    ) -> Result<bool, LocalizeError> {
        let id = edit.id;
        let node = live_node(tx, id, line).await?;
        if node == edit.text {
            return Ok(false);
        }
        let norm = fold(&edit.text);
        let Some(key) = tx.node_key(id).await? else {
            return Err(missing(line));
        };
        let mut probe = key.clone();
        probe.norm = Some(norm.clone());
        if tx.group_members(&probe).await?.iter().any(|m| *m != id) {
            report.collisions.push(line);
            return Ok(false);
        }
        let at = now_ms();
        tx.set_node_name(id, &edit.text, &norm, at).await?;
        self.record(
            tx,
            Change::NodeUpdate(
                id,
                NodeSet {
                    v: RENAME_V,
                    set: NodeFields {
                        name: Some(edit.text.clone()),
                        summary: None,
                        status: None,
                    },
                },
            ),
        )
        .await?;
        let old_norm = fold(&node);
        if old_norm != norm && tx.insert_alias(id, &node, &old_norm, at).await? {
            self.record(
                tx,
                Change::NodeAddAlias(
                    id,
                    NodeAddAlias {
                        v: PAYLOAD_V,
                        alias: node,
                    },
                ),
            )
            .await?;
        }
        Ok(true)
    }

    async fn resummarize(
        &self,
        tx: &mut dyn WriteTx,
        edit: &LocalizeEdit,
        line: usize,
    ) -> Result<bool, LocalizeError> {
        live_node(tx, edit.id, line).await?;
        if tx.node_summary(edit.id).await?.as_deref() == Some(edit.text.as_str()) {
            return Ok(false);
        }
        tx.set_node_summary(edit.id, &edit.text, now_ms()).await?;
        self.record(
            tx,
            Change::NodeUpdate(
                edit.id,
                NodeSet {
                    v: PAYLOAD_V,
                    set: NodeFields {
                        name: None,
                        summary: Some(edit.text.clone()),
                        status: None,
                    },
                },
            ),
        )
        .await?;
        Ok(true)
    }

    async fn renote(
        &self,
        tx: &mut dyn WriteTx,
        edit: &LocalizeEdit,
        line: usize,
    ) -> Result<bool, LocalizeError> {
        let Some(current) = tx.edge_note(edit.id).await? else {
            return Err(missing(line));
        };
        if current.as_deref() == Some(edit.text.as_str()) {
            return Ok(false);
        }
        tx.set_edge_note(edit.id, &edit.text, now_ms()).await?;
        self.record(
            tx,
            Change::EdgeUpdate(
                edit.id,
                EdgeSet {
                    v: PAYLOAD_V,
                    set: EdgeFields {
                        note: Some(edit.text.clone()),
                    },
                },
            ),
        )
        .await?;
        Ok(true)
    }
}

fn missing(line: usize) -> LocalizeError {
    LocalizeError::Edit {
        line,
        what: "no live entity with this id".to_owned(),
    }
}

async fn live_node(tx: &mut dyn WriteTx, id: Uuid, line: usize) -> Result<String, LocalizeError> {
    tx.nodes_by_prefix(&handle_key(&id))
        .await?
        .into_iter()
        .find(|n| n.id == id)
        .map(|n| n.name)
        .ok_or_else(|| missing(line))
}
