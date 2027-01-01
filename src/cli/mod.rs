use std::io::{BufRead, Write};
use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::recall::{EmbedKind, EmbeddingEngine, EmbeddingError, ModelError, ModelManager};
use crate::services::{AuthError, EvalError, ServiceError};
use crate::storage::StorageError;

pub mod admin;
pub mod backup;
pub mod bootstrap;
pub mod capture;
pub mod cloud;
pub mod cloud_banner;
pub mod cloud_ca;
pub mod cloud_relink;
pub mod cloud_tls;
pub mod config;
pub mod doctor;
pub mod eval;
pub mod forget;
pub mod init;
pub mod logging;
pub mod merge;
pub mod migrate;
pub mod own_cert;
pub mod profile;
pub mod serve;
pub mod service;
pub mod snippet;
pub mod sync;
pub mod tui;

const EMBED_BATCH: usize = 32;

#[derive(Debug, Parser)]
#[command(name = "hippocampus", version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    #[command(subcommand)]
    Model(ModelCmd),
    /// Change configuration values.
    #[command(subcommand)]
    Config(config::ConfigCmd),
    /// Create the config, database and model, then print the MCP snippet.
    Init(init::InitArgs),
    /// Install, remove or inspect the per-user background service.
    #[command(subcommand)]
    Service(service::ServiceCmd),
    /// Import data from another tool.
    #[command(subcommand)]
    Migrate(migrate::MigrateCmd),
    /// Measure recall quality on a query set.
    Eval(eval::EvalArgs),
    /// Manage the cloud's admin password and device tokens (cloud must be stopped).
    #[command(subcommand)]
    Admin(admin::AdminCmd),
    /// Link this device to a cloud.
    #[command(subcommand)]
    Cloud(cloud::CloudCmd),
    /// Inspect or trigger sync with the cloud (service must be running).
    #[command(subcommand)]
    Sync(sync::SyncCmd),
    /// Queue this Claude Code session for archiving (run by the SessionEnd hook; reads the hook input on stdin).
    Capture,
    /// Print Claude Code hook settings.
    #[command(subcommand)]
    Hook(capture::HookCmd),
    /// Erase a node, document or conversation from every replica (service must be running).
    Forget(forget::ForgetArgs),
    /// Merge two near-duplicate nodes on every replica (service must be running).
    Merge(merge::MergeArgs),
    /// Edit your profile section in $EDITOR (service must be running).
    #[command(subcommand)]
    Profile(profile::ProfileCmd),
    /// Search, browse and edit local settings in a terminal UI (service must be running).
    Tui,
    /// Write a consistent copy of the SQLite database.
    Backup(backup::BackupArgs),
    /// Check the service, database, model, sync and disk encryption.
    Doctor,
    /// Run the local MCP service.
    Serve(serve::ServeArgs),
    /// Embed JSONL strings from stdin; write one JSON f32 array per line.
    Embed {
        #[arg(long)]
        model_dir: PathBuf,
        #[arg(long, value_enum)]
        kind: EmbedKind,
    },
}

#[derive(Debug, Subcommand)]
pub enum ModelCmd {
    /// Download and verify the embedding model files.
    Fetch {
        /// Defaults to the configured model directory.
        #[arg(long)]
        dir: Option<PathBuf>,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum CliError {
    #[error(transparent)]
    Model(#[from] ModelError),
    #[error(transparent)]
    Embedding(#[from] EmbeddingError),
    #[error("i/o error")]
    Io(#[from] std::io::Error),
    #[error("invalid JSONL input")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Service(#[from] ServiceError),
    #[error(transparent)]
    Config(#[from] config::ConfigError),
    #[error(transparent)]
    Migrate(#[from] crate::services::migrate::MigrateError),
    #[error(transparent)]
    Localize(#[from] crate::services::LocalizeError),
    #[error(transparent)]
    Eval(#[from] EvalError),
    #[error("recall regressed: {0} metrics dropped more than 0.02")]
    Regressed(usize),
    #[error(transparent)]
    Unit(#[from] service::UnitError),
    #[error(
        "cannot bind {0}: a non-loopback address needs a token; run: hippocampus config set local.auth token"
    )]
    NonLoopback(SocketAddr),
    #[error("no data directory found, pass --db")]
    NoDataDir,
    #[error(transparent)]
    Authority(#[from] crate::services::AuthorityError),
    #[error(transparent)]
    TlsSettings(#[from] cloud_tls::TlsSettingsError),
    #[error(transparent)]
    OwnCert(#[from] own_cert::OwnCertError),
    #[error("cannot set up TLS: {0}")]
    Tls(#[from] rustls::Error),
    #[error("cloud mode needs {0}")]
    CloudArg(&'static str),
    #[error("database url scheme not supported: {0}")]
    EngineUnsupported(String),
    #[error("invalid postgres database url")]
    InvalidDatabaseUrl,
    #[error(transparent)]
    Auth(#[from] AuthError),
    #[error(transparent)]
    CloudCa(#[from] cloud_ca::CaError),
    #[error(transparent)]
    CloudUrl(#[from] crate::domain::UrlError),
    #[error(transparent)]
    Refused(#[from] crate::domain::TransportError),
    #[error(
        "no terminal to ask: pipe the password with --password-stdin, or pass --yes to forget without a prompt"
    )]
    NoTerminal,
    #[error("no terminal to ask: pass --yes to merge without a prompt")]
    NoTerminalMerge,
    #[error("no terminal for the editor: run `hippocampus profile edit` from a terminal")]
    NoEditorTerminal,
    #[error("hippocampus tui needs an interactive terminal")]
    NoTuiTerminal,
    #[error("{0}")]
    Merge(String),
    #[error("{0}")]
    Profile(String),
    #[error("{0}")]
    ProfileRejected(String),
    #[error("{0}")]
    Backup(String),
    #[error("doctor found {0} failing check(s)")]
    DoctorFailed(u32),
    #[error("{0}")]
    Link(String),
    #[error("{0}")]
    Sync(String),
    #[error("{0}")]
    Forget(String),
    #[error("capture failed: {0}")]
    Capture(&'static str),
    #[error(
        "the local service is using the database; stop it (Ctrl-C on `hippocampus serve`, or `hippocampus service uninstall`), run this again, then start it"
    )]
    ServiceRunning,
    #[error(
        "already linked to {0}; to move it or replace its token, run: hippocampus cloud relink <url>"
    )]
    AlreadyLinked(String),
    #[error("cannot reach the cloud")]
    Transport,
    #[error(transparent)]
    Relink(#[from] cloud_relink::RelinkFailure),
    #[error(transparent)]
    Trust(#[from] crate::sync::first_contact::TrustError),
    #[error("the cloud is running on {0}; stop it first (docker compose stop), then retry")]
    CloudRunning(String),
    #[error("cannot read admin password file {}", path.display())]
    AdminPasswordFile {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error(transparent)]
    AdminPassword(#[from] crate::domain::secret::PasswordError),
}

pub fn run(cli: Cli) -> Result<(), CliError> {
    match cli.command {
        Command::Model(ModelCmd::Fetch { dir }) => {
            let dir = match dir {
                Some(dir) => dir,
                None => config::default_model_dir(&config::ConfigFile::default_location()?)?,
            };
            let paths = ModelManager::new(dir).fetch()?;
            println!("{}", paths.model.display());
            println!("{}", paths.tokenizer.display());
            Ok(())
        }
        Command::Config(cmd) => config::run(cmd),
        Command::Init(args) => init::run(args),
        Command::Service(cmd) => service::run(cmd),
        Command::Migrate(cmd) => migrate::run(cmd),
        Command::Admin(cmd) => admin::run(cmd),
        Command::Cloud(cmd) => cloud::run(cmd),
        Command::Sync(cmd) => sync::run(cmd),
        Command::Capture => capture::run(),
        Command::Hook(cmd) => capture::run_hook(cmd),
        Command::Forget(args) => forget::run(args),
        Command::Merge(args) => merge::run(args),
        Command::Profile(cmd) => profile::run(cmd),
        Command::Tui => tui::run(config::ConfigFile::default_location()?.load_or_default()?),
        Command::Backup(args) => backup::run(args),
        Command::Doctor => doctor::run(),
        Command::Eval(args) => eval::run(args),
        Command::Serve(args) => serve::run(args),
        Command::Embed { model_dir, kind } => embed(model_dir, kind),
    }
}

fn embed(model_dir: PathBuf, kind: EmbedKind) -> Result<(), CliError> {
    let paths = ModelManager::new(model_dir).verify()?;
    let engine = EmbeddingEngine::load(&paths)?;
    let mut out = std::io::stdout().lock();
    let mut batch: Vec<String> = Vec::with_capacity(EMBED_BATCH);
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        batch.push(serde_json::from_str(&line)?);
        if batch.len() == EMBED_BATCH {
            flush(&engine, kind, &mut batch, &mut out)?;
        }
    }
    flush(&engine, kind, &mut batch, &mut out)
}

fn flush(
    engine: &EmbeddingEngine,
    kind: EmbedKind,
    batch: &mut Vec<String>,
    out: &mut impl Write,
) -> Result<(), CliError> {
    let texts: Vec<&str> = batch.iter().map(String::as_str).collect();
    for vector in engine.embed(kind, &texts)? {
        serde_json::to_writer(&mut *out, &vector)?;
        out.write_all(b"\n")?;
    }
    batch.clear();
    Ok(())
}
