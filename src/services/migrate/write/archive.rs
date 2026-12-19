use super::super::{MigrateError, Plan};
use crate::domain::Change;
use crate::domain::blob_id;
use crate::domain::change::{AttachmentAdd, BlobCreate, ConversationSet, PAYLOAD_V};
use crate::schemas::BlobFiles;
use crate::services::memory::MemoryService;
use crate::storage::WriteTx;
use crate::storage::blob::{BlobStore, Put};

impl MemoryService {
    pub(super) fn write_blob_files(
        plan: &Plan,
        store: &BlobStore,
    ) -> Result<BlobFiles, MigrateError> {
        let mut files = BlobFiles {
            written: 0,
            existing: 0,
        };
        for b in &plan.blobs {
            let bytes = std::fs::read(&b.src)?;
            match store.put(&b.blob.sha256, &bytes)? {
                Put::Written => files.written += 1,
                Put::Existing => files.existing += 1,
            }
        }
        if !plan.blobs.is_empty() {
            store.sync()?;
        }
        Ok(files)
    }

    pub(super) async fn write_archive(
        &self,
        tx: &mut dyn WriteTx,
        plan: &Plan,
        n: &mut u64,
    ) -> Result<(), MigrateError> {
        for p in &plan.blobs {
            let b = &p.blob;
            tx.insert_blob(b).await?;
            let create = BlobCreate {
                v: PAYLOAD_V,
                sha256: b.sha256.clone(),
                mime: b.mime.clone(),
                size: b.size,
                created_at: b.at_ms,
            };
            self.rec(tx, n, Change::BlobCreate(blob_id(&b.sha256), create))
                .await?;
        }
        for a in &plan.attachments {
            tx.insert_attachment(a).await?;
            let add = AttachmentAdd {
                v: PAYLOAD_V,
                owner: a.owner,
                blob_sha256: a.blob_sha256.clone(),
                caption: a.caption.clone(),
                created_at: a.at_ms,
            };
            self.rec(tx, n, Change::AttachmentAdd(a.owner_id, add))
                .await?;
        }
        for c in &plan.conversations {
            tx.insert_conversation(c).await?;
            let set = ConversationSet {
                v: PAYLOAD_V,
                client: c.client.clone(),
                external_id: c.external_id.clone(),
                title: c.title.clone(),
                text: c.text.clone(),
                project: c.project.clone(),
                started_at: c.started_at,
                ended_at: c.ended_at,
                msg_count: c.msg_count,
                raw_sha256: c.raw_sha256.clone(),
                created_at: c.at_ms,
            };
            self.rec(tx, n, Change::ConversationSet(c.id, set)).await?;
        }
        Ok(())
    }
}
