pub mod disk;

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;

use self::disk::Encryption;
use super::CliError;
use super::sync::service_addr;
use crate::recall::{ModelError, ModelManager};
use crate::schemas::config::Config;
use crate::schemas::{DoctorReport, LoserLine, SemanticState, SyncStatus};
use crate::services::{MemoryService, SemanticService};
use crate::storage::sqlite::SqliteStorage;
use crate::storage::{Storage, StorageError};

const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
const HOUR_MS: i64 = 3_600_000;
const STALE_MS: i64 = 24 * HOUR_MS;
const RESTART: &str = "restart the service";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
    Pass,
    Warn,
    Fail,
    Skip,
}

struct Check {
    level: Level,
    name: &'static str,
    detail: String,
    lines: Vec<String>,
}

impl Check {
    fn new(level: Level, name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            level,
            name,
            detail: detail.into(),
            lines: Vec::new(),
        }
    }

    fn render(&self, out: &mut String) {
        let label = match self.level {
            Level::Pass => "PASS",
            Level::Warn => "WARN",
            Level::Fail => "FAIL",
            Level::Skip => "SKIP",
        };
        let _ = writeln!(out, "{label}  {:<10}  {}", self.name, self.detail);
        for line in &self.lines {
            let _ = writeln!(out, "      {line}");
        }
    }
}

enum Fetch<T> {
    Ok(T),
    Down,
    Unauthorized,
    Status(u16),
    Unreadable,
}

fn fetch<T: DeserializeOwned>(config: &Config, path: &str) -> Fetch<T> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(FETCH_TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .build()
        .into();
    let mut request = agent.get(format!("http://{}{path}", service_addr(config)));
    if let Some(token) = &config.local.token {
        request = request.header("Authorization", format!("Bearer {token}"));
    }
    let Ok(mut response) = request.call() else {
        return Fetch::Down;
    };
    match response.status().as_u16() {
        200 => response
            .body_mut()
            .read_to_string()
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .map_or(Fetch::Unreadable, Fetch::Ok),
        401 => Fetch::Unauthorized,
        other => Fetch::Status(other),
    }
}

fn epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn mode_warning(db: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(db).ok()?.permissions().mode() & 0o777;
        (mode & !0o600 != 0).then(|| format!("file mode is {mode:04o}, expected 0600"))
    }
    #[cfg(not(unix))]
    {
        let _ = db;
        None
    }
}

fn database(report: &DoctorReport, db: &Path) -> Check {
    if !report.quick_check {
        return Check::new(Level::Fail, "database", "integrity check failed");
    }
    let warnings: Vec<String> = mode_warning(db)
        .into_iter()
        .chain(
            report
                .purge_pending
                .then(|| "a purge is pending; restart the service to finish it".to_owned()),
        )
        .collect();
    match warnings.split_first() {
        None => Check::new(Level::Pass, "database", "integrity ok"),
        Some((first, rest)) => {
            let mut check = Check::new(Level::Warn, "database", first.clone());
            check.lines = rest.to_vec();
            check
        }
    }
}

fn model(dir: &Path, semantic: Option<SemanticState>) -> Check {
    match ModelManager::new(dir.to_path_buf()).verify() {
        Ok(_) if semantic == Some(SemanticState::Off) => Check::new(
            Level::Warn,
            "model",
            format!("model files ok but semantic search is off; {RESTART}"),
        ),
        Ok(_) => Check::new(Level::Pass, "model", "model files ok"),
        Err(ModelError::Missing { .. }) => Check::new(
            Level::Warn,
            "model",
            "recall is FTS-only; run: hippocampus model fetch",
        ),
        Err(e @ ModelError::ChecksumMismatch { .. }) => {
            Check::new(Level::Fail, "model", e.to_string())
        }
        Err(e) => Check::new(
            Level::Warn,
            "model",
            format!("cannot verify the model: {e}"),
        ),
    }
}

fn encryption(state: Encryption) -> Check {
    match state {
        Encryption::On => Check::new(Level::Pass, "encryption", "disk encryption is on"),
        Encryption::Off => Check::new(
            Level::Warn,
            "encryption",
            "disk encryption is off; turn on FileVault/BitLocker/LUKS (D7.1)",
        ),
        Encryption::Unknown(reason) => {
            Check::new(Level::Warn, "encryption", format!("cannot tell ({reason})"))
        }
    }
}

fn sync_up(status: &SyncStatus, now_ms: i64) -> Check {
    if !status.linked {
        return Check::new(Level::Pass, "sync", "not linked; local only");
    }
    if status.halted {
        return Check::new(Level::Fail, "sync", super::sync::HALTED);
    }
    let mut warnings = Vec::new();
    if let Some(error) = &status.last_error {
        warnings.push(format!(
            "last sync failed ({})",
            super::sync::kind_name(error.kind)
        ));
        warnings.extend(error.kind.advice().iter().map(|line| line.to_string()));
    }
    if status.blobs_missing > 0 {
        warnings.push(format!("{} blob(s) missing", status.blobs_missing));
    }
    let stale = status
        .last_success_ms
        .is_none_or(|at| now_ms - at > STALE_MS);
    if status.pending > 0 && stale {
        warnings.push(format!(
            "{} change(s) pending and no sync in 24 h",
            status.pending
        ));
    }
    match warnings.split_first() {
        None => Check::new(
            Level::Pass,
            "sync",
            format!("linked, {} pending", status.pending),
        ),
        Some((first, rest)) => {
            let mut check = Check::new(Level::Warn, "sync", first.clone());
            check.lines = rest.to_vec();
            check
        }
    }
}

fn sync_down(linked: bool, pending: Option<u64>) -> Check {
    match (linked, pending) {
        (false, _) => Check::new(Level::Pass, "sync", "not linked; local only"),
        (true, Some(n)) => Check::new(
            Level::Warn,
            "sync",
            format!("service not running, {n} pending"),
        ),
        (true, None) => Check::new(Level::Warn, "sync", "service not running"),
    }
}

fn loser_line(line: &LoserLine) -> String {
    let date = chrono::DateTime::from_timestamp_millis(line.at_ms)
        .unwrap_or_default()
        .format("%Y-%m-%d");
    let client: String = line.client.chars().filter(|c| !c.is_control()).collect();
    let device: String = line
        .device
        .chars()
        .filter(|c| !c.is_control())
        .take(8)
        .collect();
    format!(
        "{} rev {} ({date}) device {device} client {client}",
        line.section.as_str(),
        line.rev
    )
}

fn persona(report: &DoctorReport) -> Check {
    if report.losers.is_empty() {
        return Check::new(Level::Pass, "persona", "no losing versions");
    }
    let mut check = Check::new(
        Level::Warn,
        "persona",
        format!("{} losing version(s)", report.losers.len()),
    );
    check.lines = report.losers.iter().map(loser_line).collect();
    check
}

fn skipped(name: &'static str, why: &str) -> Check {
    Check::new(Level::Skip, name, why)
}

struct Live {
    service: Check,
    version: Check,
    database: Check,
    sync: Check,
    persona: Check,
    semantic: Option<SemanticState>,
}

impl Live {
    fn blind(service: Check, why: &str) -> Self {
        Self {
            service,
            version: skipped("version", why),
            database: skipped("database", why),
            sync: skipped("sync", why),
            persona: skipped("persona", why),
            semantic: None,
        }
    }
}

fn up(config: &Config, db: &Path, status: &SyncStatus) -> Live {
    let service = Check::new(
        Level::Pass,
        "service",
        format!("running on {}", service_addr(config)),
    );
    let sync = sync_up(status, epoch_ms());
    let cli_version = env!("CARGO_PKG_VERSION");
    match fetch::<DoctorReport>(config, "/v1/doctor") {
        Fetch::Ok(report) => Live {
            service,
            version: if report.version == cli_version {
                Check::new(Level::Pass, "version", cli_version)
            } else {
                Check::new(
                    Level::Warn,
                    "version",
                    format!(
                        "service {} differs from CLI {cli_version}; {RESTART}",
                        report.version
                    ),
                )
            },
            database: database(&report, db),
            sync,
            persona: persona(&report),
            semantic: Some(report.semantic),
        },
        other => {
            let detail = match other {
                Fetch::Status(404) => format!("service is older than this CLI; {RESTART}"),
                _ => format!("cannot read the service report; {RESTART}"),
            };
            let why = "the service holds the database";
            Live {
                version: Check::new(Level::Warn, "version", detail),
                database: skipped("database", why),
                sync,
                persona: skipped("persona", why),
                ..Live::blind(service, why)
            }
        }
    }
}

enum Opened {
    Report(Box<DoctorReport>, u64),
    Locked,
    Failed(String),
}

async fn open_in_process(db: &Path) -> Opened {
    let storage = match SqliteStorage::open(db).await {
        Ok(storage) => Arc::new(storage),
        Err(StorageError::Locked { .. }) => return Opened::Locked,
        Err(e) => return Opened::Failed(format!("cannot open: {e}")),
    };
    let result = async {
        let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
            .await
            .map_err(|e| e.to_string())?;
        let report = memory.doctor_report().await.map_err(|e| e.to_string())?;
        let pending = storage.pending_count().await.map_err(|e| e.to_string())?;
        Ok::<_, String>((report, pending))
    }
    .await;
    storage.close().await;
    match result {
        Ok((report, pending)) => Opened::Report(Box::new(report), pending),
        Err(e) => Opened::Failed(format!("cannot read: {e}")),
    }
}

fn down(config: &Config, db: &Path) -> Result<Live, CliError> {
    let service = Check::new(
        Level::Fail,
        "service",
        "not running; run: hippocampus service install, or hippocampus serve",
    );
    let linked = config.cloud.is_some();
    let why = "service is not running";
    if !db.is_file() {
        return Ok(Live {
            database: Check::new(
                Level::Fail,
                "database",
                "not initialized; run hippocampus init",
            ),
            sync: sync_down(linked, None),
            persona: skipped("persona", "database unavailable"),
            ..Live::blind(service, why)
        });
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    Ok(match runtime.block_on(open_in_process(db)) {
        Opened::Report(report, pending) => Live {
            database: database(&report, db),
            sync: sync_down(linked, Some(pending)),
            persona: persona(&report),
            ..Live::blind(service, why)
        },
        Opened::Locked => Live {
            database: Check::new(Level::Warn, "database", "in use, retry"),
            sync: sync_down(linked, None),
            persona: skipped("persona", "database in use"),
            ..Live::blind(service, why)
        },
        Opened::Failed(detail) => Live {
            database: Check::new(Level::Fail, "database", detail),
            sync: sync_down(linked, None),
            persona: skipped("persona", "database unavailable"),
            ..Live::blind(service, why)
        },
    })
}

pub fn run() -> Result<(), CliError> {
    let config = super::config::ConfigFile::default_location()?.load_or_default()?;
    run_with(&config, disk::probe, &mut std::io::stdout().lock())
}

pub fn run_with(
    config: &Config,
    probe: impl Fn(&Path) -> Encryption,
    out: &mut impl Write,
) -> Result<(), CliError> {
    let db = config.db_path()?;
    let model_dir = config.model_dir_path()?;
    let live = match fetch::<SyncStatus>(config, "/v1/sync/status") {
        Fetch::Ok(status) => up(config, &db, &status),
        Fetch::Down => down(config, &db)?,
        Fetch::Unauthorized => Live::blind(
            Check::new(
                Level::Fail,
                "service",
                "local token mismatch; check local.token in the config",
            ),
            "service rejected the token",
        ),
        Fetch::Status(_) | Fetch::Unreadable => Live::blind(
            Check::new(Level::Fail, "service", "answers, but not as expected"),
            "service answer unusable",
        ),
    };
    let data_dir = db.parent().unwrap_or(Path::new("."));
    let checks = [
        live.service,
        live.version,
        live.database,
        model(&model_dir, live.semantic),
        live.sync,
        encryption(probe(data_dir)),
        live.persona,
    ];
    let mut text = String::new();
    for check in &checks {
        check.render(&mut text);
    }
    out.write_all(text.as_bytes())?;
    match checks.iter().filter(|c| c.level == Level::Fail).count() {
        0 => Ok(()),
        n => Err(CliError::DoctorFailed(n as u32)),
    }
}
