use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::Subcommand;

use super::CliError;
use super::config::ConfigFile;
use super::sync::{Verb, local_request, service_addr};
use crate::domain::transcript::valid_session_id;
use crate::schemas::config::Config;
use crate::schemas::{CAPTURE_V, CaptureAccepted, CaptureSpool, HookInput};
use crate::services::spool_dir;

const STDIN_MAX_BYTES: u64 = 64 * 1024;
const POKE_TIMEOUT: Duration = Duration::from_secs(2);
const HOOK_HINT: &str = "Merge this into the project's .claude/settings.json. hippocampus never edits Claude Code settings.";

pub const HOOK_SNIPPET: &str = r#"{
  "hooks": {
    "SessionEnd": [
      {
        "hooks": [
          { "type": "command", "command": "hippocampus capture", "timeout": 10 }
        ]
      }
    ]
  }
}
"#;

#[derive(Debug, Subcommand)]
pub enum HookCmd {
    /// Print the Claude Code SessionEnd hook settings that archive sessions.
    Print,
}

pub fn run_hook(cmd: HookCmd) -> Result<(), CliError> {
    match cmd {
        HookCmd::Print => {
            print!("{HOOK_SNIPPET}");
            eprintln!("{HOOK_HINT}");
            Ok(())
        }
    }
}

pub fn run() -> Result<(), CliError> {
    let config = ConfigFile::default_location()?.load_or_default()?;
    run_with(
        &config,
        std::io::stdin().lock(),
        std::env::var_os("CLAUDE_PROJECT_DIR"),
        epoch_ms(),
    )
}

fn epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn run_with(
    config: &Config,
    stdin: impl Read,
    project_dir: Option<OsString>,
    now_ms: i64,
) -> Result<(), CliError> {
    let mut bytes = Vec::new();
    stdin
        .take(STDIN_MAX_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|_| CliError::Capture("cannot read the hook input"))?;
    let input: HookInput = serde_json::from_slice(&bytes)
        .map_err(|_| CliError::Capture("the hook input is not valid"))?;
    if !valid_session_id(&input.session_id) || !input.transcript_path.is_absolute() {
        return Err(CliError::Capture("the hook input is not valid"));
    }
    let project = project_name(project_dir.as_deref().map(Path::new), input.cwd.as_deref());
    let spool = CaptureSpool {
        v: CAPTURE_V,
        session_id: input.session_id,
        transcript_path: input.transcript_path,
        project,
        queued_at_ms: now_ms,
    };
    let dir = spool_dir(
        &config
            .db_path()
            .map_err(|_| CliError::Capture("cannot find the data directory"))?,
    );
    write_spool(&dir, &spool).map_err(|_| CliError::Capture("cannot queue the session"))?;
    let _ = local_request::<(), CaptureAccepted>(
        service_addr(config),
        config.local.token.as_deref(),
        "/v1/capture",
        Verb::Post(None),
        POKE_TIMEOUT,
        |_, _| CliError::Capture("the service did not accept the poke"),
    );
    Ok(())
}

fn project_name(project_dir: Option<&Path>, cwd: Option<&str>) -> Option<String> {
    project_dir
        .or(cwd.map(Path::new))
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
}

fn write_spool(dir: &Path, spool: &CaptureSpool) -> std::io::Result<()> {
    create_private_dir(dir)?;
    let file = dir.join(format!("{}.json", spool.session_id));
    let tmp: PathBuf = dir.join(format!("{}.{}.tmp", spool.session_id, std::process::id()));
    let result = write_private(&tmp, &serde_json::to_vec(spool)?).and_then(|()| {
        std::fs::rename(&tmp, &file)?;
        #[cfg(unix)]
        std::fs::File::open(dir)?.sync_all()?;
        Ok(())
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
