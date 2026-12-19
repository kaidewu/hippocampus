use std::time::Instant;

use uuid::Uuid;

use super::memory::{Candidate, MemoryService, Pick, ServiceError};
use super::read::{first_line, invalid, node_label};
use crate::domain::change::{REDACT_V, Redact, RedactTarget};
use crate::domain::{Change, ErrorCode, HandleKind, Issue, NodeType, handle_key, parse_handle};
use crate::schemas::{
    FORGET_V, ForgetDoc, ForgetDone, ForgetPreview, ForgetRequest, ForgetResponse, HandleKindName,
    PurgeName,
};
use crate::storage::{DocLine, Purge, Storage, StorageError};
use crate::sync::{Applier, ApplyError};

struct Target {
    id: Uuid,
    handle_key: String,
    label: String,
}

pub(super) fn apply_failure(e: ApplyError) -> ServiceError {
    match e {
        ApplyError::Storage(e) => ServiceError::Storage(e),
        _ => ServiceError::Storage(StorageError::Corrupt("redact cascade failed")),
    }
}

pub(super) fn purge_name(p: Purge) -> PurgeName {
    match p {
        Purge::Done => PurgeName::Done,
        Purge::Busy => PurgeName::Busy,
        Purge::Clean => PurgeName::Clean,
    }
}

pub(super) async fn reject_forgotten(
    storage: &dyn Storage,
    kind: HandleKind,
    given: &str,
    key: &str,
) -> Result<(), ServiceError> {
    let target = match kind {
        HandleKind::Node => RedactTarget::Node,
        HandleKind::Document => RedactTarget::Document,
    };
    let hit = storage
        .redacted_ids(target)
        .await?
        .iter()
        .any(|id| handle_key(id).starts_with(key));
    if hit {
        return Err(invalid(
            "handle",
            Issue::new(ErrorCode::Forgotten, format!("{given} was forgotten")),
        ));
    }
    Ok(())
}

impl MemoryService {
    pub(super) async fn reject_forgotten(
        &self,
        kind: HandleKind,
        given: &str,
        key: &str,
    ) -> Result<(), ServiceError> {
        reject_forgotten(self.storage.as_ref(), kind, given, key).await
    }

    async fn forget_target(
        &self,
        kind: HandleKind,
        given: &str,
        key: &str,
    ) -> Result<Target, ServiceError> {
        if kind == HandleKind::Node {
            let n = self.node_target(given, key).await?;
            return Ok(Target {
                label: node_label(&n),
                id: n.id,
                handle_key: n.handle_key,
            });
        }
        let (cands, rows): (Vec<Candidate>, Vec<Target>) = self
            .storage
            .documents_by_prefix(key)
            .await?
            .into_iter()
            .map(|d| {
                let label = format!("{} {}", d.date_label, d.kind);
                let c = Candidate {
                    key: d.handle_key.clone(),
                    label: label.clone(),
                };
                (
                    c,
                    Target {
                        id: d.id,
                        handle_key: d.handle_key,
                        label,
                    },
                )
            })
            .unzip();
        if rows.is_empty() {
            self.reject_forgotten(kind, given, key).await?;
        }
        match self.pick(kind, given, &cands).await? {
            Pick::One(i) => rows
                .into_iter()
                .nth(i)
                .ok_or(ServiceError::Storage(StorageError::Corrupt("pick index"))),
            Pick::Bad(issue) => Err(invalid("handle", issue)),
        }
    }
}

struct Scope {
    members: Vec<Uuid>,
    docs: Vec<DocLine>,
    aliases: u32,
    links: u32,
    attachments: u32,
}

impl MemoryService {
    pub(super) fn backup_count(&self) -> u32 {
        let Some(dir) = self.blobs.as_ref().and_then(|b| b.root().parent()) else {
            return 0;
        };
        std::fs::read_dir(dir.join("backups")).map_or(0, |d| d.count() as u32)
    }

    async fn preview(
        &self,
        kind: HandleKind,
        target: &Target,
        scope: &Scope,
    ) -> Result<ForgetPreview, ServiceError> {
        let handle = self
            .storage
            .shortest_handles(kind, std::slice::from_ref(&target.handle_key))
            .await?
            .into_iter()
            .next()
            .ok_or(StorageError::Corrupt("missing handle"))?;
        let doc_keys: Vec<String> = scope
            .docs
            .iter()
            .map(|d| d.doc.handle_key.clone())
            .collect();
        let doc_handles = self
            .storage
            .shortest_handles(HandleKind::Document, &doc_keys)
            .await?;
        let documents = scope
            .docs
            .iter()
            .zip(doc_handles)
            .map(|(d, handle)| ForgetDoc {
                handle,
                date: d.doc.date_label.clone(),
                kind: d.doc.kind,
                first_line: first_line(&d.first_line),
            })
            .collect();
        Ok(ForgetPreview {
            v: FORGET_V,
            handle,
            kind: match kind {
                HandleKind::Node => HandleKindName::Node,
                HandleKind::Document => HandleKindName::Document,
            },
            label: target.label.clone(),
            target_id: *scope.members.last().unwrap_or(&target.id),
            merged: scope.members.len().saturating_sub(1) as u32,
            aliases: scope.aliases,
            links: scope.links,
            attachments: scope.attachments,
            documents,
            backups: self.backup_count(),
        })
    }
}

impl MemoryService {
    pub async fn forget(&self, req: ForgetRequest) -> Result<ForgetResponse, ServiceError> {
        let started = Instant::now();
        if req.v != FORGET_V {
            return Err(invalid(
                "v",
                Issue::new(ErrorCode::Unsupported, "unsupported forget version"),
            ));
        }
        let (kind, key) = parse_handle(&req.handle).map_err(|i| invalid("handle", i))?;
        let target = self.forget_target(kind, &req.handle, &key).await?;
        let mut tx = self.storage.begin_write().await?;
        let mut scope = Scope {
            members: vec![target.id],
            docs: Vec::new(),
            aliases: 0,
            links: 0,
            attachments: 0,
        };
        if kind == HandleKind::Node {
            let id = tx.resolve_node(target.id).await?;
            let key = tx.node_key(id).await?.ok_or_else(|| gone(&req.handle))?;
            if key.node_type == NodeType::Self_ {
                return Err(invalid(
                    "handle",
                    Issue::new(
                        ErrorCode::NotForgettable,
                        "the Self node cannot be forgotten",
                    ),
                ));
            }
            let mut members: Vec<Uuid> = Applier::new(tx.as_mut())
                .component(id)
                .await
                .map_err(apply_failure)?
                .into_iter()
                .map(|r| r.id)
                .collect();
            members.retain(|m| *m != id);
            members.push(id);
            scope.members = members;
            let card = self
                .storage
                .node_card(id)
                .await?
                .ok_or_else(|| gone(&req.handle))?;
            scope.aliases = card.aliases.len() as u32;
            scope.links = card.edges.len() as u32;
            scope.docs = card.docs;
        } else {
            scope.links = self.storage.document_nodes(target.id).await?.len() as u32;
        }
        for m in &scope.members {
            scope.attachments += tx.attachment_blobs(*m).await?.len() as u32;
        }
        let id = *scope.members.last().unwrap_or(&target.id);
        let Some(confirm) = req.confirm else {
            drop(tx);
            return Ok(ForgetResponse::Preview(
                self.preview(kind, &target, &scope).await?,
            ));
        };
        if confirm != id {
            return Err(invalid(
                "confirm",
                Issue::new(
                    ErrorCode::Changed,
                    "changed since the preview; run forget again",
                ),
            ));
        }
        let mut targets: Vec<(Uuid, RedactTarget)> = scope
            .members
            .iter()
            .map(|m| (*m, kind_target(kind)))
            .collect();
        if req.with_documents {
            targets.extend(
                scope
                    .docs
                    .iter()
                    .map(|d| (d.doc.id, RedactTarget::Document)),
            );
        }
        let mut stamps = Vec::with_capacity(targets.len());
        for (m, t) in &targets {
            let change = Change::Redact(
                *m,
                Redact {
                    v: REDACT_V,
                    target: *t,
                },
            );
            stamps.push(self.record(tx.as_mut(), change).await?);
        }
        let mut applier = Applier::new(tx.as_mut());
        for ((m, t), hlc) in targets.iter().zip(stamps) {
            applier
                .redact(*m, *t, hlc.ms as i64)
                .await
                .map_err(apply_failure)?;
        }
        let dropped = applier.dropped().to_vec();
        tx.commit().await?;
        self.semantic.apply(Vec::new(), &dropped);
        let purge = self.purge_if_pending().await;
        tracing::info!(
            kind = if kind == HandleKind::Node {
                "node"
            } else {
                "document"
            },
            members = scope.members.len(),
            edges = scope.links,
            documents = targets.len() - scope.members.len(),
            blobs = scope.attachments,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "forget"
        );
        Ok(ForgetResponse::Done(ForgetDone {
            v: FORGET_V,
            redacted: targets.len() as u32,
            purge: purge_name(purge),
        }))
    }
}

fn kind_target(kind: HandleKind) -> RedactTarget {
    match kind {
        HandleKind::Node => RedactTarget::Node,
        HandleKind::Document => RedactTarget::Document,
    }
}

fn gone(given: &str) -> ServiceError {
    invalid(
        "handle",
        Issue::new(ErrorCode::UnknownHandle, format!("{given} matches nothing")),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::recall::embedding::EMBEDDING_DIM;
    use crate::schemas::RememberInput;
    use crate::services::SemanticService;
    use crate::storage::sqlite::SqliteStorage;
    use crate::storage::{ChunkVector, EmbedOwner, OwnerVectors, Storage};

    #[tokio::test]
    async fn forget_drops_vectors() {
        let dir = tempfile::TempDir::new().unwrap();
        let storage: Arc<dyn Storage> =
            Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
        let semantic = Arc::new(SemanticService::off());
        let svc = MemoryService::open(storage, semantic.clone())
            .await
            .unwrap();
        let input: RememberInput =
            serde_json::from_str(r#"{"text":"Met Pia Lund at the pier today."}"#).unwrap();
        let handle = svc
            .remember(input, "test")
            .await
            .unwrap()
            .document
            .unwrap()
            .handle;
        let request = |confirm: Option<Uuid>| ForgetRequest {
            v: FORGET_V,
            handle: handle.clone(),
            with_documents: false,
            confirm,
        };
        let ForgetResponse::Preview(p) = svc.forget(request(None)).await.unwrap() else {
            panic!("expected preview");
        };
        semantic.apply(
            vec![OwnerVectors {
                owner: EmbedOwner::Document,
                id: p.target_id,
                content_hash: "h".into(),
                chunks: vec![ChunkVector {
                    start: 0,
                    end: 5,
                    vector: vec![0.0; EMBEDDING_DIM],
                }],
            }],
            &[],
        );
        assert_eq!(semantic.vectors().len(), (0, 1));
        svc.forget(request(Some(p.target_id))).await.unwrap();
        assert_eq!(semantic.vectors().len(), (0, 0));
    }
}
