use uuid::Uuid;

use super::apply::ApplyError;
use crate::domain::{
    Change, ChangeRecord, Hlc, blob_id, conversation_id, document_id, edge_id, fold, is_sha256_hex,
    marker_id, persona_id, text_hash,
};

const MAX_DEVICE_ID: usize = 64;

pub(crate) fn check(rec: &ChangeRecord) -> Result<(), ApplyError> {
    let invalid = |reason| ApplyError::Invalid {
        change_id: rec.change_id,
        reason,
    };
    let ensure = |ok: bool, reason| ok.then_some(()).ok_or_else(|| invalid(reason));
    let id_matches = |derived: Uuid| ensure(derived == rec.change.entity_id(), "id mismatch");

    ensure(
        (1..=MAX_DEVICE_ID).contains(&rec.device_id.len())
            && rec.device_id.bytes().all(|b| b.is_ascii_graphic()),
        "bad device id",
    )?;
    match &rec.change {
        Change::NodeCreate(_, p) => ensure(!fold(&p.name).is_empty(), "empty name"),
        Change::NodeAddAlias(_, p) => ensure(!fold(&p.alias).is_empty(), "empty alias"),
        Change::DocumentCreate(_, p) => {
            ensure(text_hash(&p.text) == p.text_hash, "text hash mismatch")?;
            id_matches(document_id(&p.text_hash))
        }
        Change::EdgeCreate(_, p) => id_matches(edge_id(&p.src_id, &p.dst_id, &p.edge_type)),
        Change::PersonaSet(_, p) => {
            id_matches(persona_id(p.section))?;
            ensure(Hlc::parse(&p.base_rev).is_ok(), "bad base_rev")
        }
        Change::BlobCreate(_, p) => {
            ensure(is_sha256_hex(&p.sha256), "bad sha256")?;
            id_matches(blob_id(&p.sha256))
        }
        Change::ConversationSet(_, p) => {
            ensure(
                p.raw_sha256.as_deref().is_none_or(is_sha256_hex),
                "bad sha256",
            )?;
            id_matches(conversation_id(&p.client, &p.external_id))
        }
        Change::MarkerSet(_, p) => {
            ensure(is_sha256_hex(&p.source_sha256), "bad sha256")?;
            id_matches(marker_id(&p.name))
        }
        Change::AttachmentAdd(_, p) => ensure(is_sha256_hex(&p.blob_sha256), "bad sha256"),
        _ => Ok(()),
    }
}
