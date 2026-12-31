use std::time::Instant;

use super::memory::MemoryService;
use crate::domain::{ChangeRecord, Hlc};
use crate::sync::{Applier, ApplyError, ApplyReport, check};

impl MemoryService {
    pub async fn apply(&self, changes: &[ChangeRecord]) -> Result<ApplyReport, ApplyError> {
        self.apply_in(changes, None).await
    }

    /// Applies a pulled page and advances the pull cursor in the same transaction.
    /// A page with `next_cursor == after` and no changes needs no call.
    pub async fn apply_pulled(
        &self,
        changes: &[ChangeRecord],
        cursor: i64,
    ) -> Result<ApplyReport, ApplyError> {
        self.apply_in(changes, Some(cursor)).await
    }

    async fn apply_in(
        &self,
        changes: &[ChangeRecord],
        cursor: Option<i64>,
    ) -> Result<ApplyReport, ApplyError> {
        let started = Instant::now();
        let mut tx = self.storage.begin_write().await?;
        let mut applier = Applier::new(tx.as_mut());
        let mut newest = Hlc::ZERO;
        for rec in changes {
            check(rec)?;
            applier.apply_one(rec).await?;
            newest = newest.max(rec.hlc);
        }
        let dropped = applier.dropped().to_vec();
        let report = applier.into_report();
        if let Some(cursor) = cursor {
            tx.set_pull_cursor(cursor).await?;
        }
        // Before the commit: a local write that starts after it must tick later than these records.
        self.clock.observe(newest);
        tx.commit().await?;
        self.semantic.apply(Vec::new(), &dropped);
        self.purge_if_pending().await;
        tracing::info!(
            applied = report.applied,
            duplicates = report.duplicates,
            regrouped = report.regrouped,
            redacted = report.redacted,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "apply"
        );
        Ok(report)
    }
}
