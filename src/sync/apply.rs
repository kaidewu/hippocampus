use uuid::Uuid;

use crate::domain::change::EdgeCreate;
use crate::domain::{
    AttachmentOwner, Change, ChangeError, ChangeRecord, NodeType, OriginalEntity, Stamp,
    StampField, StampRule, ThreadStatement, ThreadStatus, blob_id, edge_id, fold, handle_key,
};
use crate::storage::{
    NewAttachment, NewBlob, NewConversation, NewDocument, NewEdge, NewNode, NewOriginal,
    PersonaRow, StorageError, WriteTx,
};

#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    #[error("storage failure")]
    Storage(#[from] StorageError),
    #[error("change {change_id} is invalid: {reason}")]
    Invalid {
        change_id: Uuid,
        reason: &'static str,
    },
    #[error("change {change_id} needs a newer hippocampus ({entity}/{op} v{v})")]
    Unsupported {
        change_id: Uuid,
        entity: String,
        op: String,
        v: u8,
    },
    #[error("change {change_id} references an entity this replica has not seen")]
    MissingDependency { change_id: Uuid },
}

impl ApplyError {
    pub fn from_change(change_id: Uuid, e: ChangeError) -> Self {
        match e {
            ChangeError::Unsupported { entity, op, v } => ApplyError::Unsupported {
                change_id,
                entity,
                op,
                v,
            },
            ChangeError::Malformed(_) => ApplyError::Invalid {
                change_id,
                reason: "malformed payload",
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ApplyReport {
    pub applied: u32,
    pub duplicates: u32,
    pub regrouped: u32,
    pub redacted: u32,
}

pub(crate) struct Applier<'t> {
    pub(super) tx: &'t mut dyn WriteTx,
    pub(super) report: ApplyReport,
    pub(super) dropped: Vec<Uuid>,
}

pub(super) enum Ref {
    Live(Uuid),
    Dead,
}

pub(super) struct Target {
    pub id: Uuid,
    pub src: Uuid,
    pub dst: Uuid,
}

pub(super) fn stamp(rec: &ChangeRecord) -> Stamp {
    Stamp {
        hlc: rec.hlc,
        device_id: rec.device_id.clone(),
    }
}

impl<'t> Applier<'t> {
    pub fn new(tx: &'t mut dyn WriteTx) -> Self {
        Self {
            tx,
            report: ApplyReport::default(),
            dropped: Vec::new(),
        }
    }

    pub fn dropped(&self) -> &[Uuid] {
        &self.dropped
    }

    pub fn into_report(self) -> ApplyReport {
        self.report
    }

    pub async fn apply_one(&mut self, rec: &ChangeRecord) -> Result<(), ApplyError> {
        let id = rec.change.entity_id();
        let is_redact = matches!(rec.change, Change::Redact(..));
        if !is_redact {
            self.cascade_dead(rec).await?;
        }
        let tombstoned = !is_redact && self.tx.is_tombstoned(id).await?;
        if !self.tx.append_applied(rec, tombstoned).await? {
            self.report.duplicates += 1;
            return Ok(());
        }
        self.report.applied += 1;
        if tombstoned {
            return Ok(());
        }
        match &rec.change {
            Change::Redact(id, r) => self.redact(*id, r.target, rec.hlc.ms as i64).await,
            Change::Scrubbed(id, _) => Ok(self.tx.add_tombstone(*id).await?),
            Change::NodeMerge(id, p) => {
                let cid = rec.change_id;
                let loser = self.node_ref(*id, cid).await?;
                let survivor = self.node_ref(p.survivor_id, cid).await?;
                if let (Ref::Live(_), Ref::Live(_)) = (loser, survivor) {
                    self.regroup_from(*id, rec.hlc.ms as i64).await?;
                }
                Ok(())
            }
            Change::NodeCreate(id, _) => {
                self.effect(rec).await?;
                self.regroup_on_collision(*id, rec.hlc.ms as i64).await
            }
            _ => self.effect(rec).await,
        }
    }

    async fn cascade_dead(&mut self, rec: &ChangeRecord) -> Result<(), ApplyError> {
        match &rec.change {
            Change::EdgeCreate(id, p) => {
                if self.tx.is_tombstoned(p.src_id).await? || self.tx.is_tombstoned(p.dst_id).await?
                {
                    self.tx.add_tombstone(*id).await?;
                }
            }
            Change::AttachmentAdd(id, p) if self.tx.is_tombstoned(*id).await? => {
                self.kill_blob(&p.blob_sha256).await?;
            }
            Change::ConversationSet(id, p) if self.tx.is_tombstoned(*id).await? => {
                if let Some(sha) = &p.raw_sha256 {
                    self.kill_blob(sha).await?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) async fn kill_blob(&mut self, sha256: &str) -> Result<(), ApplyError> {
        let id = blob_id(sha256);
        self.tx.add_tombstone(id).await?;
        self.tx.scrub_changes(id).await?;
        self.tx.kill_blob(sha256).await?;
        self.tx.request_purge().await?;
        Ok(())
    }

    async fn regroup_on_collision(&mut self, id: Uuid, at_ms: i64) -> Result<(), ApplyError> {
        let Some(key) = self.tx.node_key(id).await? else {
            return Ok(());
        };
        if self.tx.group_members(&key).await?.len() > 1 {
            self.regroup_from(id, at_ms).await?;
        }
        Ok(())
    }

    pub(super) async fn dead_or_missing(
        &mut self,
        id: Uuid,
        change_id: Uuid,
    ) -> Result<Ref, ApplyError> {
        if self.tx.is_tombstoned(id).await? {
            Ok(Ref::Dead)
        } else {
            Err(ApplyError::MissingDependency { change_id })
        }
    }

    pub(super) async fn node_ref(&mut self, id: Uuid, change_id: Uuid) -> Result<Ref, ApplyError> {
        if self.tx.node_exists(id).await? {
            return Ok(Ref::Live(self.tx.resolve_node(id).await?));
        }
        self.dead_or_missing(id, change_id).await
    }

    pub(super) async fn doc_ref(&mut self, id: Uuid, change_id: Uuid) -> Result<Ref, ApplyError> {
        if self.tx.document_exists(id).await? {
            return Ok(Ref::Live(id));
        }
        self.dead_or_missing(id, change_id).await
    }

    pub(super) async fn blob_present(
        &mut self,
        sha256: &str,
        change_id: Uuid,
    ) -> Result<bool, ApplyError> {
        let id = blob_id(sha256);
        if self.tx.is_tombstoned(id).await? {
            Ok(false)
        } else if self.tx.change_exists(id).await? {
            Ok(true)
        } else {
            Err(ApplyError::MissingDependency { change_id })
        }
    }

    pub(super) async fn target(
        &mut self,
        edge: Uuid,
        change_id: Uuid,
    ) -> Result<Option<Target>, ApplyError> {
        let origin = self
            .tx
            .edge_origin(edge)
            .await?
            .ok_or(ApplyError::MissingDependency { change_id })?;
        if self.tx.is_tombstoned(origin.src).await? || self.tx.is_tombstoned(origin.dst).await? {
            return Ok(None);
        }
        let src = self.tx.resolve_node(origin.src).await?;
        let dst = self.tx.resolve_node(origin.dst).await?;
        if src == dst && origin.src != origin.dst {
            return Ok(None);
        }
        let id = edge_id(&src, &dst, &origin.edge_type);
        Ok(Some(Target { id, src, dst }))
    }

    pub(super) async fn name_norm_of(&mut self, id: Uuid) -> Result<Option<String>, ApplyError> {
        let key = handle_key(&id);
        let refs = self.tx.nodes_by_prefix(&key).await?;
        Ok(refs.into_iter().find(|n| n.id == id).map(|n| fold(&n.name)))
    }
}

impl Applier<'_> {
    pub(super) async fn effect(&mut self, rec: &ChangeRecord) -> Result<(), ApplyError> {
        let cid = rec.change_id;
        let at_ms = rec.hlc.ms as i64;
        let stamp = stamp(rec);
        match &rec.change {
            Change::NodeCreate(id, p) => {
                if !self.tx.node_exists(*id).await? {
                    let node = NewNode {
                        id: *id,
                        handle_key: handle_key(id),
                        node_type: p.node_type,
                        name: p.name.clone(),
                        name_norm: fold(&p.name),
                        summary: None,
                        at_ms: p.created_at,
                    };
                    self.tx.insert_node(&node).await?;
                }
                if let Some(summary) = &p.summary {
                    self.set_summary(*id, summary, &stamp, cid).await?;
                }
            }
            Change::NodeUpdate(id, p) => {
                if let Some(name) = &p.set.name {
                    self.set_name(*id, name, &stamp, cid).await?;
                }
                if let Some(summary) = &p.set.summary {
                    self.set_summary(*id, summary, &stamp, cid).await?;
                }
                if let Some(status) = p.set.status {
                    self.set_status(*id, status, &stamp, cid).await?;
                }
            }
            Change::NodeAddAlias(id, p) => {
                let Ref::Live(node) = self.node_ref(*id, cid).await? else {
                    return Ok(());
                };
                let norm = fold(&p.alias);
                if self.name_norm_of(node).await?.as_deref() != Some(norm.as_str()) {
                    self.tx.upsert_alias(node, &p.alias, &norm, at_ms).await?;
                }
            }
            Change::DocumentCreate(id, p) => {
                if self
                    .tx
                    .claim(*id, StampField::Create, &stamp, StampRule::Earlier)
                    .await?
                {
                    let doc = NewDocument {
                        id: *id,
                        handle_key: handle_key(id),
                        kind: p.kind,
                        author: p.author,
                        client: p.client.clone(),
                        lang: p.lang.clone(),
                        text: p.text.clone(),
                        text_hash: p.text_hash.clone(),
                        occurred_at: p.occurred_at.clone(),
                        at_ms: p.created_at,
                    };
                    self.tx.put_document(&doc).await?;
                }
            }
            Change::NodeDocumentAdd(id, p) => {
                let Ref::Live(node) = self.node_ref(*id, cid).await? else {
                    return Ok(());
                };
                let Ref::Live(doc) = self.doc_ref(p.document_id, cid).await? else {
                    return Ok(());
                };
                self.tx.link_node_document(node, doc, at_ms).await?;
            }
            Change::EdgeCreate(_, p) => self.edge_create(rec, p, &stamp).await?,
            Change::EdgeUpdate(id, p) => {
                let Some(note) = &p.set.note else {
                    return Ok(());
                };
                if let Some(t) = self.target(*id, cid).await? {
                    self.set_note(t.id, note, &stamp).await?;
                }
            }
            _ => self.effect_rest(rec, &stamp).await?,
        }
        Ok(())
    }

    async fn set_name(
        &mut self,
        id: Uuid,
        name: &str,
        stamp: &Stamp,
        cid: Uuid,
    ) -> Result<(), ApplyError> {
        let Ref::Live(node) = self.node_ref(id, cid).await? else {
            return Ok(());
        };
        if self
            .tx
            .claim(id, StampField::Name, stamp, StampRule::Later)
            .await?
        {
            let (norm, at_ms) = (fold(name), stamp.hlc.ms as i64);
            self.tx.set_node_name(id, name, &norm, at_ms).await?;
            // A merged node keeps the survivor's name; its own new name stays findable.
            if node != id && self.name_norm_of(node).await?.as_deref() != Some(norm.as_str()) {
                self.tx.upsert_alias(node, name, &norm, at_ms).await?;
            }
        }
        Ok(())
    }

    async fn set_summary(
        &mut self,
        id: Uuid,
        summary: &str,
        stamp: &Stamp,
        cid: Uuid,
    ) -> Result<(), ApplyError> {
        let Ref::Live(node) = self.node_ref(id, cid).await? else {
            return Ok(());
        };
        if self
            .tx
            .claim(node, StampField::Summary, stamp, StampRule::Later)
            .await?
        {
            self.tx
                .set_node_summary(node, summary, stamp.hlc.ms as i64)
                .await?;
        }
        Ok(())
    }

    async fn set_status(
        &mut self,
        id: Uuid,
        status: ThreadStatus,
        stamp: &Stamp,
        cid: Uuid,
    ) -> Result<(), ApplyError> {
        let Ref::Live(node) = self.node_ref(id, cid).await? else {
            return Ok(());
        };
        // Before the claim: a merged node of another type keeps neither state nor stamp.
        let key = self.tx.node_key(node).await?;
        if key.is_none_or(|k| k.node_type != NodeType::OpenThread) {
            return Ok(());
        }
        if self
            .tx
            .claim(node, StampField::Status, stamp, StampRule::Later)
            .await?
        {
            let at_ms = stamp.hlc.ms as i64;
            self.tx
                .set_thread_statement(node, ThreadStatement { status, at_ms })
                .await?;
        }
        Ok(())
    }

    async fn set_note(&mut self, edge: Uuid, note: &str, stamp: &Stamp) -> Result<(), ApplyError> {
        if self
            .tx
            .claim(edge, StampField::Note, stamp, StampRule::Later)
            .await?
        {
            self.tx
                .set_edge_note(edge, note, stamp.hlc.ms as i64)
                .await?;
        }
        Ok(())
    }

    async fn edge_create(
        &mut self,
        rec: &ChangeRecord,
        p: &EdgeCreate,
        stamp: &Stamp,
    ) -> Result<(), ApplyError> {
        let cid = rec.change_id;
        let src = self.node_ref(p.src_id, cid).await?;
        let dst = self.node_ref(p.dst_id, cid).await?;
        if matches!(src, Ref::Dead) || matches!(dst, Ref::Dead) {
            return Ok(());
        }
        let Some(t) = self.target(rec.change.entity_id(), cid).await? else {
            return Ok(());
        };
        let source_doc_id = match p.source_doc_id {
            None => None,
            Some(d) => match self.doc_ref(d, cid).await? {
                Ref::Live(d) => Some(d),
                Ref::Dead => None,
            },
        };
        let won = self
            .tx
            .claim(t.id, StampField::Create, stamp, StampRule::Earlier)
            .await?;
        let edge = NewEdge {
            id: t.id,
            src: t.src,
            dst: t.dst,
            edge_type: p.edge_type.as_str().to_owned(),
            note: None,
            source_doc_id,
            at_ms: p.created_at,
        };
        self.tx.put_edge(&edge, won).await?;
        match &p.note {
            Some(note) => self.set_note(t.id, note, stamp).await,
            None => Ok(()),
        }
    }
}

impl Applier<'_> {
    async fn effect_rest(&mut self, rec: &ChangeRecord, stamp: &Stamp) -> Result<(), ApplyError> {
        let cid = rec.change_id;
        match &rec.change {
            Change::PersonaSet(id, p) => {
                if self
                    .tx
                    .claim(*id, StampField::Content, stamp, StampRule::Later)
                    .await?
                {
                    let row = PersonaRow {
                        section: p.section,
                        content: p.content.clone(),
                        updated_by: p.client.clone(),
                        rev: rec.hlc,
                    };
                    self.tx.put_persona(&row).await?;
                }
            }
            Change::OriginalSet(id, p) => {
                let key = match p.entity {
                    OriginalEntity::Node => self.node_ref(*id, cid).await?,
                    OriginalEntity::Document => self.doc_ref(*id, cid).await?,
                    OriginalEntity::Edge => match self.target(*id, cid).await? {
                        Some(t) => Ref::Live(t.id),
                        None => Ref::Dead,
                    },
                };
                let Ref::Live(key) = key else {
                    return Ok(());
                };
                let field = StampField::Original(p.field);
                if self.tx.claim(key, field, stamp, StampRule::Later).await? {
                    let original = NewOriginal {
                        entity_id: key,
                        entity: p.entity,
                        field: p.field,
                        lang: p.lang.clone(),
                        text: p.text.clone(),
                        at_ms: p.created_at,
                    };
                    self.tx.put_original(&original).await?;
                }
            }
            Change::BlobCreate(id, p) => {
                if self
                    .tx
                    .claim(*id, StampField::Create, stamp, StampRule::Earlier)
                    .await?
                {
                    let blob = NewBlob {
                        sha256: p.sha256.clone(),
                        mime: p.mime.clone(),
                        size: p.size,
                        at_ms: p.created_at,
                    };
                    self.tx.put_blob(&blob).await?;
                }
            }
            Change::AttachmentAdd(id, p) => {
                let owner = match p.owner {
                    AttachmentOwner::Node => self.node_ref(*id, cid).await?,
                    AttachmentOwner::Document => self.doc_ref(*id, cid).await?,
                };
                let Ref::Live(owner_id) = owner else {
                    return Ok(());
                };
                if !self.blob_present(&p.blob_sha256, cid).await? {
                    return Ok(());
                }
                let attachment = NewAttachment {
                    owner_id,
                    owner: p.owner,
                    blob_sha256: p.blob_sha256.clone(),
                    caption: p.caption.clone(),
                    at_ms: p.created_at,
                };
                self.tx.upsert_attachment(&attachment).await?;
            }
            Change::ConversationSet(id, p) => {
                let raw_sha256 = match &p.raw_sha256 {
                    Some(sha) if !self.blob_present(sha, cid).await? => None,
                    other => other.clone(),
                };
                if self
                    .tx
                    .claim(*id, StampField::Row, stamp, StampRule::Later)
                    .await?
                {
                    let conversation = NewConversation {
                        id: *id,
                        client: p.client.clone(),
                        external_id: p.external_id.clone(),
                        title: p.title.clone(),
                        text: p.text.clone(),
                        project: p.project.clone(),
                        started_at: p.started_at,
                        ended_at: p.ended_at,
                        msg_count: p.msg_count,
                        raw_sha256,
                        at_ms: p.created_at,
                    };
                    self.tx.put_conversation(&conversation).await?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
