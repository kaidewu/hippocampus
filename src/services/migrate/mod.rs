pub mod plan;
pub mod source;
pub mod write;

pub use plan::{Plan, PlannedAlias, PlannedBlob, PlannedLink, plan};
pub use source::{SourceCounts, SourceRows, read_agent_k};

use crate::storage::StorageError;
use crate::storage::blob::BlobError;

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error("agent-k database not found")]
    SourceMissing,
    #[error("agent-k has {bytes} bytes of unsaved WAL; quit agent-k and retry")]
    PendingWal { bytes: u64 },
    #[error("unsupported agent-k schema {found:?}; expected 0012")]
    Unsupported { found: String },
    #[error("agent-k database changed while it was read; quit agent-k and retry")]
    SourceChanged,
    #[error("bad agent-k row: {table} id {id}: {what}")]
    BadSource {
        table: &'static str,
        id: i64,
        what: &'static str,
    },
    #[error("migration plan does not add up for {entity}")]
    PlanMismatch { entity: &'static str },
    #[error("the agent-k migration already ran (migration:agent-k marker present)")]
    AlreadyMigrated,
    #[error(
        "cannot confirm with the cloud that agent-k was not migrated yet; run this on the home network"
    )]
    CloudUnconfirmed,
    #[error("target memory is not empty; migrate into a fresh database")]
    TargetNotEmpty,
    #[error(
        "target database is in use by the hippocampus service; run `hippocampus service uninstall` first, or migrate before `hippocampus service install`"
    )]
    TargetInUse,
    #[error("count mismatch on {entity}: expected {expected}, found {actual}; nothing was written")]
    CountMismatch {
        entity: &'static str,
        expected: u64,
        actual: u64,
    },
    #[error("cannot read agent-k database")]
    Source(#[source] sqlx::Error),
    #[error("i/o error reading agent-k database")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Blob(#[from] BlobError),
    #[error("target database is in the agent-k folder; pass --db with another folder")]
    TargetBesideSource,
}

impl MigrateError {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::SourceMissing => "source_missing",
            Self::PendingWal { .. } => "pending_wal",
            Self::Unsupported { .. } => "unsupported",
            Self::SourceChanged => "source_changed",
            Self::BadSource { .. } => "bad_source",
            Self::PlanMismatch { .. } => "plan_mismatch",
            Self::AlreadyMigrated => "already_migrated",
            Self::CloudUnconfirmed => "cloud_unconfirmed",
            Self::TargetNotEmpty => "target_not_empty",
            Self::TargetInUse => "target_in_use",
            Self::CountMismatch { .. } => "count_mismatch",
            Self::Source(_) => "source",
            Self::Io(_) => "io",
            Self::Storage(_) => "storage",
            Self::Blob(_) => "blob",
            Self::TargetBesideSource => "target_beside_source",
        }
    }
}
