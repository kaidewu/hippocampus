use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::Mutex;
use uuid::Uuid;

use super::memory::{MemoryService, ServiceError, now_ms};
use crate::domain::change::{BlobCreate, ConversationSet, PAYLOAD_V};
use crate::domain::transcript::{CLIENT, normalize, valid_session_id};
use crate::domain::{Change, blob_id, conversation_id};
use crate::schemas::{CAPTURE_V, CaptureSpool};
use crate::storage::blob::{Put, hex_digest};
use crate::storage::{NewBlob, NewConversation, StorageError};

pub const RAW_MIME: &str = "application/x-ndjson";
const SPOOL_MAX_BYTES: u64 = 4096;
const TRANSCRIPT_MAX_BYTES: u64 = 256 * 1024 * 1024;
const PROJECT_MAX_CHARS: usize = 200;
const RAW_MAX_BYTES: usize = crate::schemas::MAX_BLOB_BYTES;

pub fn spool_dir(db: &Path) -> PathBuf {
    db.parent().unwrap_or(Path::new("")).join("capture")
}

pub struct Captured {
    pub session_id: String,
    pub project: Option<String>,
    pub raw: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureOutcome {
    Captured { turns: i64 },
    Unchanged,
    Empty,
    Forgotten,
}

impl CaptureOutcome {
    fn name(self) -> &'static str {
        match self {
            Self::Captured { .. } => "captured",
            Self::Unchanged => "unchanged",
            Self::Empty => "empty",
            Self::Forgotten => "forgotten",
        }
    }
}

impl MemoryService {
    pub async fn capture(&self, c: Captured) -> Result<CaptureOutcome, ServiceError> {
        let Captured {
            session_id,
            project,
            raw,
        } = c;
        let (t, sha, raw) = tokio::task::spawn_blocking(move || {
            let parsed = (normalize(&raw), hex_digest(&raw));
            (parsed.0, parsed.1, raw)
        })
        .await
        .map_err(|_| StorageError::Corrupt("normalize task failed"))?;
        if t.turns == 0 {
            return Ok(CaptureOutcome::Empty);
        }
        let id = conversation_id(CLIENT, &session_id);
        let dead = self.storage.tombstoned(&[id, blob_id(&sha)]).await?;
        if dead.contains(&id) {
            return Ok(CaptureOutcome::Forgotten);
        }
        let keep_raw =
            self.blobs.is_some() && raw.len() <= RAW_MAX_BYTES && !dead.contains(&blob_id(&sha));
        let wrote = match (&self.blobs, keep_raw) {
            (Some(store), true) => {
                store
                    .put(&sha, &raw)
                    .map_err(|_| StorageError::Corrupt("blob write failed"))?
                    == Put::Written
            }
            _ => false,
        };
        let project = project.map(|p| p.chars().take(PROJECT_MAX_CHARS).collect::<String>());
        let size = raw.len() as i64;
        let result = self
            .write_capture(
                id,
                &session_id,
                project,
                t,
                keep_raw.then_some((sha.clone(), size)),
            )
            .await;
        if wrote
            && !matches!(
                result,
                Ok(CaptureOutcome::Captured { .. } | CaptureOutcome::Unchanged)
            )
            && let Some(store) = &self.blobs
        {
            let _ = store.remove(&sha);
        }
        result
    }

    async fn write_capture(
        &self,
        id: Uuid,
        session_id: &str,
        project: Option<String>,
        t: crate::domain::transcript::Transcript,
        raw: Option<(String, i64)>,
    ) -> Result<CaptureOutcome, ServiceError> {
        let mut tx = self.storage.begin_write().await?;
        if tx.is_tombstoned(id).await? {
            return Ok(CaptureOutcome::Forgotten);
        }
        let now = now_ms();
        if let Some((sha, size)) = &raw {
            let known = tx.change_exists(blob_id(sha)).await?;
            if known && tx.conversation_blobs(id).await?.contains(sha) {
                return Ok(CaptureOutcome::Unchanged);
            }
            if !known {
                tx.put_blob(&NewBlob {
                    sha256: sha.clone(),
                    mime: RAW_MIME.into(),
                    size: *size,
                    at_ms: now,
                })
                .await?;
                let create = BlobCreate {
                    v: PAYLOAD_V,
                    sha256: sha.clone(),
                    mime: RAW_MIME.into(),
                    size: *size,
                    created_at: now,
                };
                self.record(tx.as_mut(), Change::BlobCreate(blob_id(sha), create))
                    .await?;
            }
        }
        let created_at = t.started_at.unwrap_or(now);
        let raw_sha256 = raw.map(|(sha, _)| sha);
        tx.put_conversation(&NewConversation {
            id,
            client: CLIENT.into(),
            external_id: session_id.into(),
            title: t.title.clone(),
            text: t.text.clone(),
            project: project.clone(),
            started_at: t.started_at,
            ended_at: t.ended_at,
            msg_count: Some(t.turns),
            raw_sha256: raw_sha256.clone(),
            at_ms: created_at,
        })
        .await?;
        let set = ConversationSet {
            v: PAYLOAD_V,
            client: CLIENT.into(),
            external_id: session_id.into(),
            title: t.title,
            text: t.text,
            project,
            started_at: t.started_at,
            ended_at: t.ended_at,
            msg_count: Some(t.turns),
            raw_sha256,
            created_at,
        };
        self.record(tx.as_mut(), Change::ConversationSet(id, set))
            .await?;
        tx.commit().await?;
        Ok(CaptureOutcome::Captured { turns: t.turns })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrainReport {
    pub captured: u32,
    pub unchanged: u32,
    pub dropped: u32,
    pub kept: u32,
}

pub struct CaptureService {
    memory: Arc<MemoryService>,
    spool: PathBuf,
    gate: Mutex<()>,
}

struct Entry {
    spool: CaptureSpool,
    bytes: Vec<u8>,
}

impl CaptureService {
    pub fn new(memory: Arc<MemoryService>, spool: PathBuf) -> Self {
        Self {
            memory,
            spool,
            gate: Mutex::new(()),
        }
    }

    fn entries(&self) -> Vec<PathBuf> {
        let Ok(dir) = std::fs::read_dir(&self.spool) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = dir
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        files
    }

    pub fn queued(&self) -> u32 {
        self.entries().len() as u32
    }

    fn read_entry(path: &Path) -> Option<Entry> {
        if std::fs::metadata(path).ok()?.len() > SPOOL_MAX_BYTES {
            return None;
        }
        let bytes = std::fs::read(path).ok()?;
        let spool: CaptureSpool = serde_json::from_slice(&bytes).ok()?;
        let named = path.file_name()?.to_str()? == format!("{}.json", spool.session_id);
        let stem = spool.transcript_path.file_stem()?.to_str()?;
        let ok = spool.v == CAPTURE_V
            && valid_session_id(&spool.session_id)
            && named
            && spool.transcript_path.is_absolute()
            && stem == spool.session_id;
        ok.then_some(Entry { spool, bytes })
    }

    pub async fn drain(&self) -> DrainReport {
        let _gate = self.gate.lock().await;
        let mut report = DrainReport::default();
        let files = self.entries();
        for (i, path) in files.iter().enumerate() {
            let started = Instant::now();
            let Some(entry) = Self::read_entry(path) else {
                let _ = std::fs::remove_file(path);
                report.dropped += 1;
                tracing::info!(outcome = "dropped", "capture");
                continue;
            };
            let id = conversation_id(CLIENT, &entry.spool.session_id);
            let raw = match std::fs::metadata(&entry.spool.transcript_path) {
                Ok(m) if m.is_file() && m.len() <= TRANSCRIPT_MAX_BYTES => {
                    tokio::fs::read(&entry.spool.transcript_path).await.ok()
                }
                _ => None,
            };
            let Some(raw) = raw else {
                let _ = std::fs::remove_file(path);
                report.dropped += 1;
                tracing::info!(conversation = %id, outcome = "dropped", "capture");
                continue;
            };
            let raw_bytes = raw.len();
            let captured = Captured {
                session_id: entry.spool.session_id.clone(),
                project: entry.spool.project.clone(),
                raw,
            };
            let outcome = match self.memory.capture(captured).await {
                Ok(o) => o,
                Err(_) => {
                    report.kept += (files.len() - i) as u32;
                    tracing::warn!(conversation = %id, outcome = "kept", "capture");
                    break;
                }
            };
            match outcome {
                CaptureOutcome::Captured { .. } => report.captured += 1,
                CaptureOutcome::Unchanged => report.unchanged += 1,
                CaptureOutcome::Empty | CaptureOutcome::Forgotten => report.dropped += 1,
            }
            if std::fs::read(path).is_ok_and(|now| now == entry.bytes) {
                let _ = std::fs::remove_file(path);
            }
            let turns = match outcome {
                CaptureOutcome::Captured { turns } => turns,
                _ => 0,
            };
            tracing::info!(
                conversation = %id,
                outcome = outcome.name(),
                turns,
                raw_bytes,
                elapsed_ms = started.elapsed().as_millis() as u64,
                "capture"
            );
        }
        report
    }
}
