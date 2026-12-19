use std::io::Write;
use std::mem::{Discriminant, discriminant};
use std::path::Path;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::CliError;
use super::sync::kind_name;
use crate::schemas::config::CloudLink;
use crate::schemas::sync::Progress;
use crate::services::{MemoryService, SemanticService, SyncService};
use crate::storage::blob::BlobStore;
use crate::storage::sqlite::SqliteStorage;
use crate::storage::{Storage, StorageError};
use crate::sync::client::SyncClient;
use crate::sync::schedule::SyncTiming;

pub fn render(p: &Progress) -> String {
    match p {
        Progress::Pushed { done } => format!("pushed {done}"),
        Progress::Changes { cursor, head } => format!("changes {cursor}/{head}"),
        Progress::Blobs { done, total } => format!("blobs {done}/{total}"),
    }
}

struct Printer<'a, W: Write> {
    out: &'a mut W,
    tty: bool,
    stage: Option<Discriminant<Progress>>,
}

impl<W: Write> Printer<'_, W> {
    fn show(&mut self, p: &Progress) {
        let line = render(p);
        let _ = if self.tty {
            let same = self.stage == Some(discriminant(p));
            let sep = if self.stage.is_some() && !same {
                "\n"
            } else {
                ""
            };
            write!(self.out, "{sep}\r{line}").and_then(|()| self.out.flush())
        } else {
            writeln!(self.out, "{line}")
        };
        self.stage = Some(discriminant(p));
    }

    fn finish(&mut self) {
        if self.tty && self.stage.take().is_some() {
            let _ = writeln!(self.out);
        }
    }
}

pub fn stopped(cursor: i64, head: i64, kind: &str) -> CliError {
    CliError::Sync(format!(
        "bootstrap stopped at {cursor}/{head}: {kind}; resume with hippocampus cloud bootstrap (or start the service)"
    ))
}

pub async fn run<W: Write + Send>(
    storage: Arc<SqliteStorage>,
    link: &CloudLink,
    db: &Path,
    tty: bool,
    out: &mut W,
) -> Result<(), CliError> {
    let dynamic: Arc<dyn Storage> = storage.clone();
    let memory = Arc::new(
        MemoryService::open(dynamic.clone(), Arc::new(SemanticService::off()))
            .await?
            .with_blobs(BlobStore::beside(db)),
    );
    let client = Arc::new(SyncClient::new(link)?);
    let sync = SyncService::new(
        memory,
        dynamic.clone(),
        client,
        BlobStore::beside(db),
        SyncTiming::default(),
    );
    let cancel = CancellationToken::new();
    let watcher = tokio::spawn({
        let cancel = cancel.clone();
        async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                cancel.cancel();
            }
        }
    });
    let mut head = 0;
    let mut printer = Printer {
        out,
        tty,
        stage: None,
    };
    let result = {
        let mut on = |p: Progress| {
            if let Progress::Changes { head: h, .. } = p {
                head = h;
            }
            printer.show(&p);
        };
        sync.bootstrap(&cancel, &mut on).await
    };
    printer.finish();
    watcher.abort();
    let cursor = |r: Result<i64, StorageError>| r.unwrap_or(0);
    let report = match result {
        Ok(_) if cancel.is_cancelled() => {
            return Err(stopped(
                cursor(dynamic.pull_cursor().await),
                head,
                "interrupted",
            ));
        }
        Ok(report) => report,
        Err(e) => {
            let kind = kind_name(e.kind());
            return Err(stopped(cursor(dynamic.pull_cursor().await), head, kind));
        }
    };
    let (cycle, blobs) = (report.cycle, report.blobs);
    tracing::info!(
        pushed = cycle.pushed,
        pulled = cycle.pulled,
        applied = cycle.applied,
        duplicates = cycle.duplicates,
        downloaded = blobs.downloaded,
        missing = blobs.missing,
        "bootstrap complete"
    );
    writeln!(
        out,
        "bootstrap complete: pulled {} (applied {}, duplicates {}), blobs downloaded {}, missing {}",
        cycle.pulled, cycle.applied, cycle.duplicates, blobs.downloaded, blobs.missing
    )?;
    if blobs.missing > 0 {
        writeln!(
            out,
            "the service retries missing blobs; see hippocampus sync status"
        )?;
    }
    dynamic.close().await;
    Ok(())
}
