use std::sync::atomic::Ordering;

use tokio_util::sync::CancellationToken;

use super::{Sink, SyncService};
use crate::schemas::sync::Progress;
use crate::schemas::{BlobReport, MAX_MISSING_QUERY};
use crate::sync::client::{PutOutcome, SyncError};

impl SyncService {
    pub(super) async fn blob_phase(
        &self,
        cancel: &CancellationToken,
        sink: &mut Sink<'_>,
    ) -> Result<BlobReport, SyncError> {
        let rows = self.storage.blob_hashes().await?;
        let (present, absent): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .partition(|(sha, _)| self.blobs.has(sha).unwrap_or(false));
        let mut upload = Vec::new();
        for chunk in present.chunks(MAX_MISSING_QUERY) {
            let hashes: Vec<String> = chunk.iter().map(|(sha, _)| sha.clone()).collect();
            match self
                .blocking(cancel, move |c| c.blobs_missing(&hashes))
                .await?
            {
                Some(missing) => upload.extend(missing),
                None => return Ok(BlobReport::default()),
            }
        }
        let total = (upload.len() + absent.len()) as u32;
        let mut report = BlobReport::default();
        let mut done = 0;
        if total > 0 {
            sink.emit(Progress::Blobs { done, total });
        }
        for sha in upload {
            match self.upload_one(cancel, sha).await? {
                None => return Ok(report),
                Some(true) => report.uploaded += 1,
                Some(false) => report.missing += 1,
            }
            done += 1;
            sink.emit(Progress::Blobs { done, total });
        }
        for (sha, size) in absent {
            match self.download_one(cancel, sha, size).await? {
                None => return Ok(report),
                Some(true) => report.downloaded += 1,
                Some(false) => report.missing += 1,
            }
            done += 1;
            sink.emit(Progress::Blobs { done, total });
        }
        self.state().blobs_missing = report.missing;
        if report.missing == 0 {
            self.blobs_dirty.store(false, Ordering::SeqCst);
        }
        tracing::info!(
            uploaded = report.uploaded,
            downloaded = report.downloaded,
            missing = report.missing,
            "sync blobs"
        );
        Ok(report)
    }

    async fn upload_one(
        &self,
        cancel: &CancellationToken,
        sha: String,
    ) -> Result<Option<bool>, SyncError> {
        let Ok(path) = self.blobs.path(&sha) else {
            return Ok(Some(false));
        };
        let outcome = self
            .blocking(cancel, move |c| c.put_blob(&sha, &path))
            .await?;
        Ok(outcome.map(|o| o == PutOutcome::Stored))
    }

    async fn download_one(
        &self,
        cancel: &CancellationToken,
        sha: String,
        size: i64,
    ) -> Result<Option<bool>, SyncError> {
        let store = self.blobs.clone();
        self.blocking(cancel, move |c| match c.get_blob(&sha)? {
            Some(bytes) if bytes.len() as i64 == size => Ok(store.put(&sha, &bytes).is_ok()),
            _ => Ok(false),
        })
        .await
    }
}
