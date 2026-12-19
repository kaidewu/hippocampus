use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use uuid::Uuid;

use super::semantic::SemanticService;
use crate::domain::{
    Change, ChangeRecord, EnglishCheck, ErrorCode, HandleKind, Hlc, HlcClock, Issue, Stamp, blob_id,
};
use crate::schemas::{FieldError, ToolError};
use crate::storage::blob::BlobStore;
use crate::storage::{Purge, Storage, StorageError, WriteTx};

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("invalid input")]
    Invalid(Vec<FieldError>),
    #[error("storage failure")]
    Storage(#[from] StorageError),
}

impl ServiceError {
    pub fn to_tool_error(&self) -> ToolError {
        match self {
            ServiceError::Invalid(issues) => ToolError::Invalid(issues.clone()),
            ServiceError::Storage(e) => {
                let error_ref = Uuid::now_v7();
                tracing::error!(%error_ref, kind = e.kind(), "storage failure");
                ToolError::Internal { error_ref }
            }
        }
    }
}

pub struct MemoryService {
    pub(super) storage: Arc<dyn Storage>,
    pub(super) clock: HlcClock,
    pub(super) english: EnglishCheck,
    pub(super) semantic: Arc<SemanticService>,
    pub(super) blobs: Option<BlobStore>,
}

pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl MemoryService {
    pub async fn open(
        storage: Arc<dyn Storage>,
        semantic: Arc<SemanticService>,
    ) -> Result<Self, ServiceError> {
        let clock = HlcClock::new(storage.last_hlc().await?);
        Ok(Self {
            storage,
            clock,
            english: EnglishCheck::new(),
            semantic,
            blobs: None,
        })
    }

    pub fn with_blobs(mut self, blobs: BlobStore) -> Self {
        self.blobs = Some(blobs);
        self
    }

    pub async fn purge_if_pending(&self) -> Purge {
        let removed = self.sweep_blobs().await;
        let pending = match self.storage.purge_pending().await {
            Ok(p) => p,
            Err(e) => {
                tracing::warn!(kind = e.kind(), "purge flag read failed");
                return Purge::Clean;
            }
        };
        if !pending {
            return Purge::Clean;
        }
        match self.storage.purge_disk().await {
            Ok(outcome) => {
                tracing::info!(?outcome, blobs_removed = removed, "purge");
                outcome
            }
            Err(e) => {
                tracing::warn!(kind = e.kind(), "purge failed");
                Purge::Busy
            }
        }
    }

    async fn sweep_blobs(&self) -> usize {
        let Some(blobs) = &self.blobs else {
            return 0;
        };
        let names = match blobs.list() {
            Ok(n) => n,
            Err(_) => {
                tracing::warn!("blob listing failed");
                return 0;
            }
        };
        let ids: Vec<Uuid> = names.iter().map(|n| blob_id(n)).collect();
        let dead = match self.storage.tombstoned(&ids).await {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(kind = e.kind(), "blob sweep lookup failed");
                return 0;
            }
        };
        let mut removed = 0;
        for (name, id) in names.iter().zip(&ids) {
            if dead.contains(id) {
                match blobs.remove(name) {
                    Ok(()) => removed += 1,
                    Err(_) => tracing::warn!("blob file removal failed"),
                }
            }
        }
        removed
    }

    pub(super) async fn record(
        &self,
        tx: &mut dyn WriteTx,
        change: Change,
    ) -> Result<Hlc, StorageError> {
        let record = ChangeRecord {
            change_id: Uuid::now_v7(),
            device_id: self.storage.device_id().to_owned(),
            hlc: self.clock.tick(),
            change,
        };
        tx.append_change(&record).await?;
        let stamp = Stamp {
            hlc: record.hlc,
            device_id: record.device_id.clone(),
        };
        for (field, rule) in record.change.stamp_slots() {
            tx.claim(record.change.entity_id(), field, &stamp, rule)
                .await?;
        }
        Ok(record.hlc)
    }
}

pub(super) fn field_error(path: impl Into<String>, issue: Issue) -> FieldError {
    FieldError {
        path: path.into(),
        code: issue.code,
        message: issue.message,
    }
}

pub(super) struct Candidate {
    pub key: String,
    pub label: String,
}

pub(super) enum Pick {
    One(usize),
    Bad(Issue),
}

pub(super) async fn pick(
    storage: &dyn Storage,
    kind: HandleKind,
    given: &str,
    cands: &[Candidate],
) -> Result<Pick, StorageError> {
    match cands {
        [] => Ok(Pick::Bad(Issue::new(
            ErrorCode::UnknownHandle,
            format!("{given} matches nothing"),
        ))),
        [_] => Ok(Pick::One(0)),
        _ => {
            let shown = &cands[..cands.len().min(5)];
            let keys: Vec<String> = shown.iter().map(|c| c.key.clone()).collect();
            let handles = storage.shortest_handles(kind, &keys).await?;
            let list: Vec<String> = handles
                .iter()
                .zip(shown)
                .map(|(h, c)| format!("{h} {}", c.label))
                .collect();
            Ok(Pick::Bad(Issue::new(
                ErrorCode::AmbiguousHandle,
                format!("{given} matches {}: {}", cands.len(), list.join(", ")),
            )))
        }
    }
}

impl MemoryService {
    pub(super) async fn pick(
        &self,
        kind: HandleKind,
        given: &str,
        cands: &[Candidate],
    ) -> Result<Pick, StorageError> {
        pick(self.storage.as_ref(), kind, given, cands).await
    }
}
