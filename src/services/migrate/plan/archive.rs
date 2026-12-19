use std::collections::HashSet;
use std::path::PathBuf;

use uuid::Uuid;

use super::{Build, bad};
use crate::domain::{AttachmentOwner, conversation_id};
use crate::services::migrate::MigrateError;
use crate::services::migrate::source::{SourceRows, SrcAttachment, SrcConversation};
use crate::storage::{NewAttachment, NewBlob, NewConversation};

#[derive(Clone, Debug)]
pub struct PlannedBlob {
    pub blob: NewBlob,
    pub src: PathBuf,
}

fn is_client(s: &str) -> bool {
    let mut chars = s.chars();
    s.len() <= 32
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn caption(a: &SrcAttachment) -> Option<String> {
    Some(a.caption.as_deref()?.trim())
        .filter(|c| !c.is_empty())
        .map(str::to_owned)
}

impl Build<'_> {
    pub(super) fn blobs(&mut self, src: &SourceRows) -> Result<(), MigrateError> {
        for b in &src.blobs {
            if b.mime.trim().is_empty() {
                return Err(bad("blobs", b.id, "empty blob mime"));
            }
            self.blobs.push(PlannedBlob {
                blob: NewBlob {
                    sha256: b.sha256.clone(),
                    mime: b.mime.trim().to_owned(),
                    size: b.size,
                    at_ms: b.created_ms,
                },
                src: b.path.clone(),
            });
        }
        Ok(())
    }

    pub(super) fn attachments(&mut self, src: &SourceRows) -> Result<(), MigrateError> {
        let known: HashSet<&str> = self.blobs.iter().map(|b| b.blob.sha256.as_str()).collect();
        let mut seen: HashSet<(Uuid, &str)> = HashSet::new();
        let mut planned = Vec::new();
        let sets = [
            (
                "node_attachment",
                AttachmentOwner::Node,
                &src.node_attachments,
            ),
            (
                "document_attachment",
                AttachmentOwner::Document,
                &src.doc_attachments,
            ),
        ];
        for (table, owner, rows) in sets {
            for a in rows {
                let owner_id = match owner {
                    AttachmentOwner::Node => match self.node_ref(table, a.id, a.owner_id)? {
                        Some(id) => id,
                        None => {
                            self.attachments_dropped.bump("dropped_node");
                            continue;
                        }
                    },
                    AttachmentOwner::Document => *self
                        .doc_ids
                        .get(&a.owner_id)
                        .ok_or_else(|| bad(table, a.id, "dangling document reference"))?,
                };
                if !known.contains(a.sha256.as_str()) {
                    return Err(bad(table, a.id, "unknown blob"));
                }
                if !seen.insert((owner_id, a.sha256.as_str())) {
                    self.attachments_dropped.bump("duplicate");
                    continue;
                }
                planned.push(NewAttachment {
                    owner_id,
                    owner,
                    blob_sha256: a.sha256.clone(),
                    caption: caption(a),
                    at_ms: a.created_ms,
                });
            }
        }
        self.attachments = planned;
        Ok(())
    }

    pub(super) fn conversations(&mut self, src: &SourceRows) -> Result<(), MigrateError> {
        let mut seen: HashSet<Uuid> = HashSet::new();
        for c in &src.conversations {
            let planned = conversation(c)?;
            if !seen.insert(planned.id) {
                return Err(bad("conversations", c.id, "duplicate conversation"));
            }
            self.conversations.push(planned);
        }
        Ok(())
    }
}

fn conversation(c: &SrcConversation) -> Result<NewConversation, MigrateError> {
    let fail = |what| bad("conversations", c.id, what);
    if !is_client(&c.source) {
        return Err(fail("bad conversation source"));
    }
    let external_id = match c.external_id.as_deref() {
        Some(e) if !e.is_empty() => e,
        _ => return Err(fail("conversation without external_id")),
    };
    if c.session_id.as_deref().is_some_and(|s| s != external_id) {
        return Err(fail("session_id differs from external_id"));
    }
    let title = c.title.trim();
    if title.is_empty() || c.content.trim().is_empty() {
        return Err(fail("empty conversation"));
    }
    if c.msg_count.is_some_and(|n| n < 0) {
        return Err(fail("negative msg_count"));
    }
    Ok(NewConversation {
        id: conversation_id(&c.source, external_id),
        client: c.source.clone(),
        external_id: external_id.to_owned(),
        title: title.to_owned(),
        text: c.content.clone(),
        project: c.project.clone().filter(|p| !p.is_empty()),
        started_at: c.started_ms,
        ended_at: c.ended_ms,
        msg_count: c.msg_count,
        raw_sha256: None,
        at_ms: c.created_ms,
    })
}
