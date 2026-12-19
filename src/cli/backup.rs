use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::Args;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection};

use super::CliError;
use super::config::ConfigFile;
use crate::storage::StorageError;
use crate::storage::blob::BlobStore;
use crate::storage::sqlite::{SqliteStorage, create_dir};

const MIB: f64 = 1024.0 * 1024.0;

#[derive(Debug, Args)]
pub struct BackupArgs {
    /// File or existing directory to write to; defaults to <db dir>/backups.
    pub dest: Option<PathBuf>,
    /// Database to copy; defaults to the configured one.
    #[arg(long)]
    pub db: Option<PathBuf>,
}

pub fn run(args: BackupArgs) -> Result<(), CliError> {
    let db = match &args.db {
        Some(db) => db.clone(),
        None => ConfigFile::default_location()?
            .load_or_default()?
            .db_path()?,
    };
    run_with(&db, args.dest.as_deref(), &mut std::io::stdout().lock())
}

pub fn run_with(db: &Path, dest: Option<&Path>, out: &mut impl Write) -> Result<(), CliError> {
    if !db.is_file() {
        return Err(CliError::Backup(format!(
            "database {} does not exist",
            db.display()
        )));
    }
    let target = destination(db, dest)?;
    let started = Instant::now();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        SqliteStorage::vacuum_into(db, &target).await?;
        if let Err(e) = verify(&target).await {
            let _ = std::fs::remove_file(&target);
            return Err(e);
        }
        Ok::<_, CliError>(())
    })?;
    let size = std::fs::metadata(&target)?.len();
    writeln!(
        out,
        "backup written: {} ({:.1} MiB, {} ms)",
        target.display(),
        size as f64 / MIB,
        started.elapsed().as_millis()
    )?;
    write!(out, "{}", blobs_note(db))?;
    Ok(())
}

fn destination(db: &Path, dest: Option<&Path>) -> Result<PathBuf, CliError> {
    let stamp = utc_stamp();
    let stem = db.file_stem().unwrap_or_default().to_string_lossy();
    let name = format!("{stem}-{stamp}.db");
    match dest {
        None => {
            let dir = db
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .join("backups");
            create_dir(&dir)?;
            Ok(dir.join(name))
        }
        Some(dest) if dest.is_dir() => Ok(dest.join(name)),
        Some(dest) => {
            let parent = dest
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            if !parent.is_dir() {
                return Err(CliError::Backup(format!(
                    "directory {} does not exist",
                    parent.display()
                )));
            }
            Ok(dest.to_path_buf())
        }
    }
}

async fn verify(copy: &Path) -> Result<(), CliError> {
    let mut conn = SqliteConnectOptions::new()
        .filename(copy)
        .read_only(true)
        .disable_statement_logging()
        .connect()
        .await
        .map_err(StorageError::from)?;
    let result: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&mut conn)
        .await
        .map_err(StorageError::from)?;
    let _ = conn.close().await;
    if result != "ok" {
        return Err(CliError::Backup(
            "the copy failed its integrity check and was removed".into(),
        ));
    }
    Ok(())
}

fn blobs_note(db: &Path) -> String {
    let blobs = BlobStore::beside(db);
    let names = blobs.list().unwrap_or_default();
    if names.is_empty() {
        return String::new();
    }
    let bytes: u64 = names
        .iter()
        .filter_map(|n| std::fs::metadata(blobs.root().join(n)).ok())
        .map(|m| m.len())
        .sum();
    format!(
        "not included: blobs in {} ({} files, {:.1} MiB); copy that folder too if you need attachments\n",
        blobs.root().display(),
        names.len(),
        bytes as f64 / MIB
    )
}

pub(super) fn utc_stamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    chrono::DateTime::from_timestamp(secs, 0)
        .unwrap_or_default()
        .format("%Y%m%dT%H%M%SZ")
        .to_string()
}
