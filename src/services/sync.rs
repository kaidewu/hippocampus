use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::Notify;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::memory::MemoryService;
use crate::schemas::sync::{BootstrapReport, Progress};
use crate::schemas::{
    BlobReport, CycleReport, PushRequest, SyncErrorInfo, SyncNowResponse, SyncStatus, WIRE_V,
    WireChange,
};
use crate::storage::blob::BlobStore;
use crate::storage::{Storage, StorageError};
use crate::sync::client::{SyncClient, SyncError};
use crate::sync::schedule::{Schedule, SyncTiming};
use crate::sync::wire;

const PUSH_ROWS: u32 = 500;
const PUSH_BYTES: usize = 4 * 1024 * 1024;

#[path = "sync_blobs.rs"]
mod blobs;

pub(super) struct Sink<'a>(Option<&'a mut (dyn FnMut(Progress) + Send)>);

impl<'a> Sink<'a> {
    fn none() -> Self {
        Sink(None)
    }

    fn emit(&mut self, p: Progress) {
        if let Some(on) = self.0.as_deref_mut() {
            on(p);
        }
    }
}

struct SyncState {
    schedule: Schedule,
    last_success_ms: Option<i64>,
    last_error: Option<SyncErrorInfo>,
    blobs_missing: u32,
}

pub struct SyncService {
    memory: Arc<MemoryService>,
    storage: Arc<dyn Storage>,
    client: Arc<SyncClient>,
    blobs: BlobStore,
    blobs_dirty: AtomicBool,
    timing: SyncTiming,
    cycle: tokio::sync::Mutex<()>,
    state: Mutex<SyncState>,
    wake: Notify,
}

fn epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl SyncService {
    pub fn new(
        memory: Arc<MemoryService>,
        storage: Arc<dyn Storage>,
        client: Arc<SyncClient>,
        blobs: BlobStore,
        timing: SyncTiming,
    ) -> Self {
        Self {
            memory,
            storage,
            client,
            blobs,
            blobs_dirty: AtomicBool::new(true),
            timing,
            cycle: tokio::sync::Mutex::new(()),
            state: Mutex::new(SyncState {
                schedule: Schedule::new(timing, Instant::now()),
                last_success_ms: None,
                last_error: None,
                blobs_missing: 0,
            }),
            wake: Notify::new(),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, SyncState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub async fn status(&self) -> Result<SyncStatus, StorageError> {
        let pending = self.storage.pending_count().await?;
        let cursor = self.storage.pull_cursor().await?;
        let state = self.state();
        let now_ms = epoch_ms();
        let next_attempt_ms = state.schedule.next_deadline().map(|at| {
            let wait = at.saturating_duration_since(Instant::now());
            now_ms + wait.as_millis() as i64
        });
        Ok(SyncStatus {
            linked: true,
            url: Some(self.client.url()),
            pending,
            cursor,
            last_success_ms: state.last_success_ms,
            last_error: state.last_error,
            next_attempt_ms,
            halted: state.schedule.halted(),
            blobs_missing: u64::from(state.blobs_missing),
        })
    }

    pub async fn now(&self) -> Result<SyncNowResponse, StorageError> {
        self.state().schedule.on_forced();
        let (report, error) = match self.execute(&CancellationToken::new(), true).await {
            Ok(report) => (Some(report), None),
            Err(info) => (None, Some(info)),
        };
        self.wake.notify_one();
        Ok(SyncNowResponse {
            report,
            error,
            status: self.status().await?,
        })
    }

    pub async fn run_cycle(&self, cancel: &CancellationToken) -> Result<CycleReport, SyncError> {
        Ok(self.cycle_with(cancel, true, &mut Sink::none()).await?.0)
    }

    pub async fn bootstrap(
        &self,
        cancel: &CancellationToken,
        on: &mut (dyn FnMut(Progress) + Send),
    ) -> Result<BootstrapReport, SyncError> {
        self.blobs_dirty.store(true, Ordering::SeqCst);
        let (cycle, blobs) = self.cycle_with(cancel, true, &mut Sink(Some(on))).await?;
        Ok(BootstrapReport { cycle, blobs })
    }

    async fn cycle_with(
        &self,
        cancel: &CancellationToken,
        pull_due: bool,
        sink: &mut Sink<'_>,
    ) -> Result<(CycleReport, BlobReport), SyncError> {
        let _flight = self.cycle.lock().await;
        let mut report = CycleReport::default();
        self.push_all(cancel, &mut report, sink).await?;
        if cancel.is_cancelled() {
            return Ok((report, BlobReport::default()));
        }
        if report.pushed > 0 || pull_due {
            self.pull_all(cancel, &mut report, sink).await?;
        }
        if report.pushed > 0 || report.applied > 0 {
            self.blobs_dirty.store(true, Ordering::SeqCst);
        }
        let blobs = if self.blobs_dirty.load(Ordering::SeqCst) && !cancel.is_cancelled() {
            self.blob_phase(cancel, sink).await?
        } else {
            BlobReport::default()
        };
        self.memory.purge_if_pending().await;
        Ok((report, blobs))
    }

    async fn blocking<T, F>(
        &self,
        cancel: &CancellationToken,
        call: F,
    ) -> Result<Option<T>, SyncError>
    where
        T: Send + 'static,
        F: FnOnce(&SyncClient) -> Result<T, SyncError> + Send + 'static,
    {
        let client = self.client.clone();
        let task = tokio::task::spawn_blocking(move || call(&client));
        tokio::select! {
            () = cancel.cancelled() => Ok(None),
            joined = task => match joined {
                Ok(result) => result.map(Some),
                Err(_) => Err(SyncError::Unreachable { status: None }),
            },
        }
    }
}

impl SyncService {
    async fn push_all(
        &self,
        cancel: &CancellationToken,
        report: &mut CycleReport,
        sink: &mut Sink<'_>,
    ) -> Result<(), SyncError> {
        loop {
            let pending = self.storage.pending_changes(PUSH_ROWS).await?;
            let (mut changes, mut bytes, mut last_seq) = (Vec::new(), 0, 0);
            for logged in &pending {
                let change: WireChange =
                    wire::encode(&logged.record).map_err(StorageError::Json)?;
                let size = serde_json::to_string(&change)
                    .map_err(StorageError::Json)?
                    .len();
                if !changes.is_empty() && bytes + size > PUSH_BYTES {
                    break;
                }
                bytes += size;
                last_seq = logged.seq;
                changes.push(change);
            }
            if changes.is_empty() {
                return Ok(());
            }
            let count = changes.len() as u32;
            let request = PushRequest { v: WIRE_V, changes };
            if self
                .blocking(cancel, move |c| c.push(&request))
                .await?
                .is_none()
            {
                return Ok(());
            }
            self.storage.mark_pushed(last_seq).await?;
            report.pushed += count;
            sink.emit(Progress::Pushed {
                done: report.pushed,
            });
        }
    }

    async fn pull_all(
        &self,
        cancel: &CancellationToken,
        report: &mut CycleReport,
        sink: &mut Sink<'_>,
    ) -> Result<(), SyncError> {
        let mut first = true;
        loop {
            let after = self.storage.pull_cursor().await?;
            let Some(page) = self.blocking(cancel, move |c| c.pull(after)).await? else {
                return Ok(());
            };
            let progressed = page.next_cursor > after;
            if page.next_cursor < after || (page.has_more && !progressed) {
                return Err(SyncError::Protocol { status: None });
            }
            if std::mem::take(&mut first) {
                sink.emit(Progress::Changes {
                    cursor: after,
                    head: page.head,
                });
            }
            let records = page
                .changes
                .into_iter()
                .map(wire::decode)
                .collect::<Result<Vec<_>, _>>()?;
            if progressed || !records.is_empty() {
                let applied = self.memory.apply_pulled(&records, page.next_cursor).await?;
                report.applied += applied.applied;
                report.duplicates += applied.duplicates;
                report.pulled += records.len() as u32;
                tracing::info!(
                    pulled = records.len(),
                    applied = applied.applied,
                    duplicates = applied.duplicates,
                    cursor = page.next_cursor,
                    "sync pull"
                );
                sink.emit(Progress::Changes {
                    cursor: page.next_cursor,
                    head: page.head,
                });
            }
            if !page.has_more || cancel.is_cancelled() {
                return Ok(());
            }
        }
    }

    async fn execute(
        &self,
        cancel: &CancellationToken,
        pull_due: bool,
    ) -> Result<CycleReport, SyncErrorInfo> {
        let result = self
            .cycle_with(cancel, pull_due, &mut Sink::none())
            .await
            .map(|(report, _)| report);
        if cancel.is_cancelled() {
            return result.map_err(|e| info_of(&e));
        }
        let pending = self.storage.pending_count().await.unwrap_or(0);
        let now = Instant::now();
        let mut state = self.state();
        match result {
            Ok(report) => {
                state.schedule.on_success(now, true);
                if pending > 0 {
                    state.schedule.on_write(now);
                }
                state.last_success_ms = Some(epoch_ms());
                state.last_error = None;
                tracing::info!(pushed = report.pushed, pulled = report.pulled, "sync cycle");
                Ok(report)
            }
            Err(error) => {
                let info = info_of(&error);
                state.schedule.on_failure(now, info.kind);
                if state.last_error.map(|e| e.kind) != Some(info.kind) {
                    tracing::warn!(kind = ?info.kind, status = ?info.status, "sync failed");
                }
                state.last_error = Some(info);
                Err(info)
            }
        }
    }

    pub fn spawn(self: Arc<Self>, shutdown: CancellationToken) -> JoinHandle<()> {
        tokio::spawn(async move { self.run(shutdown).await })
    }

    async fn run(&self, shutdown: CancellationToken) {
        let mut generation = self.storage.commit_generation();
        loop {
            let due = self.state().schedule.due(Instant::now());
            if let Some(due) = due {
                let _ = self.execute(&shutdown, due.pull).await;
            }
            if shutdown.is_cancelled() {
                return;
            }
            let latest = self.storage.commit_generation();
            if latest != generation {
                generation = latest;
                self.state().schedule.on_write(Instant::now());
            }
            let now = Instant::now();
            let deadline = self.state().schedule.next_deadline();
            let wake_at =
                deadline.map_or(now + self.timing.poll, |d| d.min(now + self.timing.poll));
            tokio::select! {
                () = shutdown.cancelled() => return,
                () = self.wake.notified() => {}
                () = tokio::time::sleep(wake_at.saturating_duration_since(now).max(Duration::from_millis(1))) => {}
            }
        }
    }
}

fn info_of(error: &SyncError) -> SyncErrorInfo {
    SyncErrorInfo {
        kind: error.kind(),
        status: error.status(),
        at_ms: epoch_ms(),
    }
}
