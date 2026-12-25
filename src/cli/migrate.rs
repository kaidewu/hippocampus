use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::{Args, Subcommand};

use super::CliError;
use super::config::{ConfigError, ConfigFile};
use super::logging::init_logging;
use crate::domain::{AGENT_K_MARKER, EnglishCheck};
use crate::schemas::{LocalizeEdit, MigrationReport, ReasonCount};
use crate::services::migrate::{MigrateError, plan, read_agent_k};
use crate::services::{MemoryService, SemanticService};
use crate::storage::blob::BlobStore;
use crate::storage::sqlite::SqliteStorage;
use crate::storage::{Storage, StorageError};
use crate::sync::client::SyncClient;

#[derive(Debug, Subcommand)]
pub enum MigrateCmd {
    /// Import the agent-k memory (nodes, edges, documents, originals, persona,
    /// conversations, blobs, attachments) once.
    AgentK(AgentKArgs),
    /// Replace names, summaries and notes from a JSONL file (the service must be stopped).
    Text(TextArgs),
}

#[derive(Debug, Args)]
pub struct TextArgs {
    /// One `{"field": "name"|"summary"|"note", "id": "...", "text": "..."}` per line.
    pub file: PathBuf,
    /// Report what would change; write nothing.
    #[arg(long)]
    pub dry_run: bool,
    /// Target database (default: the service database).
    #[arg(long)]
    pub db: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct AgentKArgs {
    /// Path to agent-k.sqlite (opened read-only, never modified).
    pub path: PathBuf,
    /// Print what would be imported; write nothing.
    #[arg(long)]
    pub dry_run: bool,
    /// Target database (default: the service database).
    #[arg(long)]
    pub db: Option<PathBuf>,
}

pub fn run(cmd: MigrateCmd) -> Result<(), CliError> {
    init_logging();
    run_with(cmd, ConfigFile::default_location)
}

pub fn run_with(
    cmd: MigrateCmd,
    config_file: impl FnOnce() -> Result<ConfigFile, ConfigError>,
) -> Result<(), CliError> {
    let args = match cmd {
        MigrateCmd::AgentK(args) => args,
        MigrateCmd::Text(args) => return text(args, config_file),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let plan =
        runtime.block_on(async { plan(read_agent_k(&args.path).await?, &EnglishCheck::new()) })?;
    if args.dry_run {
        print!("{}", report_text(&plan.report));
        return Ok(());
    }
    let config = config_file()?.load_or_default()?;
    let db = match args.db {
        Some(db) => db,
        None => config.db_path()?,
    };
    if same_dir(&db, &args.path) {
        return Err(MigrateError::TargetBesideSource.into());
    }
    if let Some(link) = &config.cloud {
        let client = SyncClient::new(link).map_err(|_| MigrateError::CloudUnconfirmed)?;
        let present = runtime
            .block_on(async {
                tokio::task::spawn_blocking(move || client.marker(AGENT_K_MARKER)).await
            })
            .map_err(|_| MigrateError::CloudUnconfirmed)?
            .map_err(|_| MigrateError::CloudUnconfirmed)?;
        if present {
            return Err(MigrateError::AlreadyMigrated.into());
        }
    }
    let report = runtime.block_on(async {
        let storage = Arc::new(SqliteStorage::open(&db).await.map_err(|e| match e {
            StorageError::Locked { .. } => CliError::Migrate(MigrateError::TargetInUse),
            e => CliError::Storage(e),
        })?);
        let dynamic: Arc<dyn Storage> = storage.clone();
        let memory = MemoryService::open(dynamic, Arc::new(SemanticService::off())).await?;
        let report = memory.migrate_agent_k(plan, &BlobStore::beside(&db)).await;
        storage.close().await;
        Ok::<_, CliError>(report?)
    })?;
    print!("{}", report_text(&report));
    println!("start the service (hippocampus serve) to build embeddings");
    Ok(())
}

fn text(
    args: TextArgs,
    config_file: impl FnOnce() -> Result<ConfigFile, ConfigError>,
) -> Result<(), CliError> {
    let edits = std::fs::read_to_string(&args.file)?
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(serde_json::from_str::<LocalizeEdit>)
        .collect::<Result<Vec<_>, _>>()?;
    let db = match args.db {
        Some(db) => db,
        None => config_file()?.load_or_default()?.db_path()?,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let report = runtime.block_on(async {
        let storage = Arc::new(SqliteStorage::open(&db).await?);
        let dynamic: Arc<dyn Storage> = storage.clone();
        let memory = MemoryService::open(dynamic, Arc::new(SemanticService::off())).await?;
        let report = memory.localize(&edits, args.dry_run).await;
        storage.close().await;
        Ok::<_, CliError>(report?)
    })?;
    println!(
        "{}changed {}, unchanged {}, name collisions on lines {:?}",
        if report.dry_run { "dry run: " } else { "" },
        report.changed,
        report.unchanged,
        report.collisions
    );
    Ok(())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let parent = |p: &Path| match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    matches!(
        (parent(a).canonicalize(), parent(b).canonicalize()),
        (Ok(x), Ok(y)) if x == y
    )
}

fn join(counts: &[ReasonCount]) -> String {
    let parts: Vec<String> = counts
        .iter()
        .map(|c| format!("{} {}", c.reason, c.n))
        .collect();
    parts.join(", ")
}

pub fn report_text(r: &MigrationReport) -> String {
    let mut out = String::new();
    let title = if r.dry_run {
        "dry run, nothing written"
    } else {
        "written and verified"
    };
    let _ = writeln!(out, "agent-k migration · {title}");
    let _ = writeln!(
        out,
        "{:<17}{:>8}{:>9}  dropped / added",
        "entity", "source", "planned"
    );
    for e in &r.entities {
        let mut notes = join(&e.dropped);
        if !e.added.is_empty() {
            let _ = write!(notes, " / {}", join(&e.added));
        }
        let line = format!("{:<17}{:>8}{:>9}  {notes}", e.entity, e.source, e.planned);
        let _ = writeln!(out, "{}", line.trim_end());
    }
    let _ = writeln!(out, "types: {}", join(&r.types));
    let _ = writeln!(out, "edge notes folded: {}", join(&r.folded));
    let _ = writeln!(out, "document lang: {}", join(&r.langs));
    let _ = writeln!(
        out,
        "blob files: {}, {} bytes, unreferenced {}",
        r.entities
            .iter()
            .find(|e| e.entity == "blobs")
            .map_or(0, |e| e.planned),
        r.blob_bytes,
        r.blobs_unreferenced
    );
    let _ = writeln!(out, "changes: {} (incl. marker)", r.changes);
    if let Some(w) = &r.written {
        let _ = writeln!(
            out,
            "written: nodes {}, node_aliases {}, edges {}, documents {}, node_documents {}, originals {}, persona {}, conversations {}, blobs {}, attachments {}, changes {}",
            w.nodes,
            w.node_aliases,
            w.edges,
            w.documents,
            w.node_documents,
            w.originals,
            w.persona,
            w.conversations,
            w.blobs,
            w.attachments,
            w.changes
        );
    }
    if let Some(f) = &r.blob_files {
        let _ = writeln!(
            out,
            "blob files: written {}, already present {}",
            f.written, f.existing
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::cli::{Cli, Command};

    fn agent_k(args: &[&str]) -> AgentKArgs {
        let cli =
            Cli::try_parse_from(["hippocampus", "migrate", "agent-k"].iter().chain(args)).unwrap();
        match cli.command {
            Command::Migrate(MigrateCmd::AgentK(a)) => a,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parses_dry_run_and_db() {
        let a = agent_k(&["src.sqlite", "--dry-run"]);
        assert!(a.dry_run && a.db.is_none());
        let a = agent_k(&["src.sqlite", "--db", "t.db"]);
        assert!(!a.dry_run);
        assert_eq!(a.db, Some(PathBuf::from("t.db")));
    }

    #[test]
    fn same_dir_maps_empty_parents_and_compares_real_dirs() {
        assert!(same_dir(Path::new("h.db"), Path::new("agent-k.sqlite")));
        let (a, b) = (
            tempfile::TempDir::new().unwrap(),
            tempfile::TempDir::new().unwrap(),
        );
        assert!(same_dir(&a.path().join("x.db"), &a.path().join("y.sqlite")));
        assert!(!same_dir(
            &a.path().join("x.db"),
            &b.path().join("y.sqlite")
        ));
        assert!(!same_dir(&a.path().join("no/x.db"), &a.path().join("no/y")));
    }

    #[test]
    fn path_is_required() {
        assert!(Cli::try_parse_from(["hippocampus", "migrate", "agent-k"]).is_err());
    }
}
