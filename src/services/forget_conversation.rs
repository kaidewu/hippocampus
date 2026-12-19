use std::time::Instant;

use super::forget::{apply_failure, purge_name};
use super::memory::{MemoryService, ServiceError};
use super::read::invalid;
use crate::domain::change::{REDACT_V, Redact, RedactTarget};
use crate::domain::transcript::CLIENT;
use crate::domain::{Change, ErrorCode, Issue, conversation_id};
use crate::schemas::{
    ConversationPreview, FORGET_V, ForgetConversationRequest, ForgetConversationResponse,
    ForgetDone,
};
use crate::storage::ConversationRef;
use crate::sync::Applier;

const MIN_PREFIX: usize = 8;
const LISTED: usize = 5;
const SHOWN_ID: usize = 12;

fn date_label(ms: Option<i64>) -> String {
    ms.and_then(chrono::DateTime::from_timestamp_millis)
        .map_or_else(|| "undated".into(), |d| d.format("%Y-%m-%d").to_string())
}

fn issue(code: ErrorCode, message: String) -> ServiceError {
    invalid("session", Issue::new(code, message))
}

impl MemoryService {
    async fn conversation_target(&self, session: &str) -> Result<ConversationRef, ServiceError> {
        let mut rows = self
            .storage
            .conversations_by_external_prefix(session)
            .await?;
        if rows.iter().any(|r| r.external_id == session) {
            rows.retain(|r| r.external_id == session);
        } else if session.len() < MIN_PREFIX {
            rows.clear();
        }
        match rows.len() {
            0 => {
                let id = conversation_id(CLIENT, session);
                let forgotten = self
                    .storage
                    .redacted_ids(RedactTarget::Conversation)
                    .await?
                    .contains(&id);
                Err(match (forgotten, session.len() < MIN_PREFIX) {
                    (true, _) => issue(
                        ErrorCode::Forgotten,
                        "the conversation was forgotten".into(),
                    ),
                    (false, true) => issue(
                        ErrorCode::InvalidHandle,
                        format!("use at least {MIN_PREFIX} characters of the session id"),
                    ),
                    _ => issue(ErrorCode::UnknownHandle, "no conversation matches".into()),
                })
            }
            1 => Ok(rows.remove(0)),
            n => {
                let list: Vec<String> = rows
                    .iter()
                    .take(LISTED)
                    .map(|r| {
                        let shown: String = r.external_id.chars().take(SHOWN_ID).collect();
                        format!("{shown} {} {}", r.client, date_label(r.started_at))
                    })
                    .collect();
                Err(issue(
                    ErrorCode::AmbiguousHandle,
                    format!("matches {n}: {}", list.join(", ")),
                ))
            }
        }
    }

    pub async fn forget_conversation(
        &self,
        req: ForgetConversationRequest,
    ) -> Result<ForgetConversationResponse, ServiceError> {
        let started = Instant::now();
        if req.v != FORGET_V {
            return Err(invalid(
                "v",
                Issue::new(ErrorCode::Unsupported, "unsupported forget version"),
            ));
        }
        let target = self.conversation_target(&req.session).await?;
        let mut tx = self.storage.begin_write().await?;
        let blobs = tx.conversation_blobs(target.id).await?.len() as u32;
        let Some(confirm) = req.confirm else {
            drop(tx);
            return Ok(ForgetConversationResponse::Preview(ConversationPreview {
                v: FORGET_V,
                target_id: target.id,
                client: target.client,
                external_id: target.external_id,
                title: target.title,
                started_at: target.started_at,
                msg_count: target.msg_count,
                raw_blobs: blobs,
                backups: self.backup_count(),
            }));
        };
        if confirm != target.id {
            return Err(invalid(
                "confirm",
                Issue::new(
                    ErrorCode::Changed,
                    "changed since the preview; run forget again",
                ),
            ));
        }
        let redact = Redact {
            v: REDACT_V,
            target: RedactTarget::Conversation,
        };
        let hlc = self
            .record(tx.as_mut(), Change::Redact(target.id, redact))
            .await?;
        Applier::new(tx.as_mut())
            .redact(target.id, RedactTarget::Conversation, hlc.ms as i64)
            .await
            .map_err(apply_failure)?;
        tx.commit().await?;
        let purge = self.purge_if_pending().await;
        tracing::info!(
            kind = "conversation",
            blobs,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "forget"
        );
        Ok(ForgetConversationResponse::Done(ForgetDone {
            v: FORGET_V,
            redacted: 1,
            purge: purge_name(purge),
        }))
    }
}
