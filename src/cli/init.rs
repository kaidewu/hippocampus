use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use clap::Args;

use super::CliError;
use super::config::ConfigFile;
use super::service;
use super::snippet::{endpoint, mcp_snippet};
use crate::api::auth::generate_token;
use crate::recall::{ModelError, ModelManager, ModelPaths};
use crate::storage::sqlite::SqliteStorage;
use crate::storage::{Storage, StorageError};

#[derive(Debug, Args)]
pub struct InitArgs {
    #[arg(long)]
    pub db: Option<PathBuf>,
    /// Directory holding (or receiving) model.onnx and tokenizer.json.
    #[arg(long)]
    pub model_dir: Option<PathBuf>,
    /// Enable the local bearer token (for shared machines).
    #[arg(long)]
    pub token: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DbState {
    Created,
    Existing,
    InUse,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ModelState {
    Ready,
    Off(&'static str),
}

#[derive(Debug)]
pub struct InitReport {
    pub config: PathBuf,
    pub config_written: bool,
    pub db: PathBuf,
    pub db_state: DbState,
    pub model_dir: PathBuf,
    pub model: ModelState,
    pub addr: SocketAddr,
    pub token: Option<String>,
}

pub fn run(args: InitArgs) -> Result<(), CliError> {
    let file = ConfigFile::default_location()?;
    let report = init(&file, &args, |dir| ModelManager::new(dir).fetch())?;
    print!("{}", render(&report));
    Ok(())
}

pub fn init(
    file: &ConfigFile,
    args: &InitArgs,
    fetch: impl FnOnce(&Path) -> Result<ModelPaths, ModelError>,
) -> Result<InitReport, CliError> {
    let before = file.load()?;
    let mut config = before.clone().unwrap_or_default();
    if let Some(db) = &args.db {
        config.db = Some(std::path::absolute(db)?);
    }
    if let Some(dir) = &args.model_dir {
        config.model_dir = Some(std::path::absolute(dir)?);
    }
    if args.token && config.local.token.is_none() {
        config.local.token = Some(generate_token().map_err(super::config::ConfigError::Random)?);
    }
    let config_written = before.as_ref() != Some(&config);
    if config_written {
        file.save(&config)?;
    }

    let db = config.db_path()?;
    let db_state = open_db(&db)?;

    let model_dir = config.model_dir_path()?;
    let model = match fetch(&model_dir) {
        Ok(_) => ModelState::Ready,
        Err(e) => ModelState::Off(reason(&e)),
    };

    Ok(InitReport {
        config: file.path().to_path_buf(),
        config_written,
        db,
        db_state,
        model_dir,
        model,
        addr: config.local.addr,
        token: config.local.token,
    })
}

fn open_db(db: &Path) -> Result<DbState, CliError> {
    let existed = db.exists();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let opened = runtime.block_on(async {
        let storage = SqliteStorage::open(db).await?;
        storage.close().await;
        Ok::<_, StorageError>(())
    });
    match opened {
        Ok(()) if existed => Ok(DbState::Existing),
        Ok(()) => Ok(DbState::Created),
        Err(StorageError::Locked { .. }) => Ok(DbState::InUse),
        Err(e) => Err(e.into()),
    }
}

fn reason(error: &ModelError) -> &'static str {
    match error {
        ModelError::Download { .. } => "download",
        ModelError::ChecksumMismatch { .. } => "checksum",
        ModelError::Missing { .. } | ModelError::Io { .. } => "io",
    }
}

pub fn render(report: &InitReport) -> String {
    let config_note = if report.config_written {
        "created or updated"
    } else {
        "unchanged"
    };
    let db_note = match report.db_state {
        DbState::Created => "created",
        DbState::Existing => "exists",
        DbState::InUse => "exists, in use by the running service",
    };
    let model_note = match report.model {
        ModelState::Ready => "verified".to_owned(),
        ModelState::Off(why) => {
            format!("semantic search off: {why} failed; retry: hippocampus model fetch")
        }
    };
    let auth_note = if report.token.is_some() {
        "token required"
    } else {
        "no token"
    };
    format!(
        "config    {} ({config_note})\ndatabase  {} ({db_note})\nmodel     {} ({model_note})\n\
         endpoint  {} ({auth_note})\n\n{}\nNext: {}\n",
        report.config.display(),
        report.db.display(),
        report.model_dir.display(),
        endpoint(report.addr),
        mcp_snippet(report.addr, report.token.as_deref()),
        next_command(std::env::current_exe().ok().as_deref()),
    )
}

fn next_command(exe: Option<&Path>) -> &'static str {
    if exe.is_some_and(service::homebrew_managed) {
        "brew services start hippocampus"
    } else {
        "hippocampus service install"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_command_points_to_brew_under_cellar() {
        let cellar = Path::new("/opt/homebrew/Cellar/hippocampus/0.1.0/bin/hippocampus");
        assert_eq!(
            next_command(Some(cellar)),
            "brew services start hippocampus"
        );
        assert_eq!(
            next_command(Some(Path::new("/usr/bin/hippocampus"))),
            "hippocampus service install"
        );
        assert_eq!(next_command(None), "hippocampus service install");
    }
}
