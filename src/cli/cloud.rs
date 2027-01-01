use std::io::{self, BufRead, IsTerminal, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::{Args, Subcommand, ValueEnum};

use super::cloud_relink::{self, RelinkArgs};
use super::config::ConfigFile;
use super::{CliError, bootstrap, cloud_ca};
use crate::domain::{
    AGENT_K_MARKER, CloudUrl, Fingerprint, marker_id, std_resolve, well_formed_device,
};
use crate::schemas::config::CloudLink;
use crate::schemas::{ErrorBody, LinkRequest, LinkResponse};
use crate::storage::blob::BlobStore;
use crate::storage::sqlite::{SqliteStorage, changes_is_empty, create_dir};
use crate::storage::{Storage, StorageError};
use crate::sync::client::SyncClient;
use crate::sync::first_contact::{Confirm, TrustError, TrustSteps};
use crate::sync::trust::CloudTrust;

const MAX_PASSWORD_BYTES: usize = 256;
const MAX_NAME_CHARS: usize = 64;
pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Subcommand)]
pub enum CloudCmd {
    /// Link this device to a cloud and store its device token.
    Link(LinkArgs),
    /// Move this linked device to another cloud address and replace its token (service must be stopped).
    Relink(RelinkArgs),
    /// Resume or repeat the replay from the cloud (service must be stopped).
    Bootstrap,
    /// Write the stored certificate authority to a new file.
    Ca { file: PathBuf },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Existing {
    Merge,
    Replace,
    Abort,
}

#[derive(Debug, Args)]
pub struct LinkArgs {
    /// Cloud address such as http://192.168.1.20:7474.
    pub url: String,
    /// Device name shown in the cloud's token list.
    #[arg(long, default_value = "device")]
    pub name: String,
    /// Read the admin password from one line of stdin instead of prompting.
    #[arg(long)]
    pub password_stdin: bool,
    /// What to do with local data: merge into the cloud, replace it (backup kept) or abort.
    #[arg(long, value_enum)]
    pub existing: Option<Existing>,
    /// SHA-256 of the cloud's authority, as its log shows it; nothing is asked.
    #[arg(long)]
    pub fingerprint: Option<Fingerprint>,
}

pub fn run(cmd: CloudCmd) -> Result<(), CliError> {
    let file = ConfigFile::default_location()?;
    let tty = io::stdout().is_terminal();
    let out = &mut io::stdout();
    match cmd {
        CloudCmd::Link(args) => {
            let ask = || ask_password(args.password_stdin);
            let choose = |pending| {
                choose_existing(
                    pending,
                    io::stdin().is_terminal(),
                    io::stdin().lock(),
                    io::stdout(),
                )
            };
            let mut confirm = ask_authority;
            let steps = terminal_steps(args.password_stdin, &mut confirm);
            link_over(&file, &args, std_resolve, steps, ask, choose, tty, out)
        }
        CloudCmd::Relink(args) => {
            let ask = || ask_password(args.password_stdin);
            let mut confirm = ask_authority;
            let steps = terminal_steps(args.password_stdin, &mut confirm);
            cloud_relink::relink_over(&file, &args, std_resolve, steps, ask, out)
        }
        CloudCmd::Bootstrap => bootstrap_with(&file, tty, out),
        CloudCmd::Ca { file: target } => {
            Ok(cloud_ca::export(&file.load_or_default()?, &target, out)?)
        }
    }
}

fn ask_password(from_stdin: bool) -> Result<String, CliError> {
    if from_stdin {
        read_password_line(io::stdin().lock())
    } else {
        terminal_password(|| rpassword::prompt_password("admin password: "))
    }
}

fn ask_authority(url: &CloudUrl, shown: Fingerprint) -> io::Result<bool> {
    confirm_authority(url, shown, io::stdin().lock(), io::stderr())
}

fn terminal_steps(password_stdin: bool, confirm: Confirm<'_>) -> TrustSteps<'_> {
    let mut steps = TrustSteps::unattended();
    if io::stdin().is_terminal() && !password_stdin {
        steps.confirm = Some(confirm);
    }
    steps
}

pub fn choose_existing(
    pending: u64,
    interactive: bool,
    mut input: impl BufRead,
    mut prompt: impl Write,
) -> Result<Existing, CliError> {
    if !interactive {
        return Err(CliError::Link(
            "local data present; pass --existing merge|replace|abort".into(),
        ));
    }
    loop {
        write!(
            prompt,
            "local data found ({pending} changes not yet synced). [m]erge, [r]eplace, [a]bort: "
        )?;
        prompt.flush()?;
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(Existing::Abort);
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "m" | "merge" => return Ok(Existing::Merge),
            "r" | "replace" => return Ok(Existing::Replace),
            "a" | "abort" => return Ok(Existing::Abort),
            _ => {}
        }
    }
}

pub fn confirm_authority(
    url: &CloudUrl,
    shown: Fingerprint,
    mut input: impl BufRead,
    mut prompt: impl Write,
) -> io::Result<bool> {
    write!(
        prompt,
        "{url} has its own certificate authority.\nfingerprint: {shown}\ncompare it with the cloud's log. Type yes to trust it: "
    )?;
    prompt.flush()?;
    let mut line = String::new();
    input.read_line(&mut line)?;
    Ok(line.trim() == "yes")
}

pub fn read_password_line(mut input: impl BufRead) -> Result<String, CliError> {
    let mut line = String::new();
    input.read_line(&mut line)?;
    let password = line.trim_end_matches(['\n', '\r']);
    if password.is_empty() || password.len() > MAX_PASSWORD_BYTES {
        return Err(CliError::Link(format!(
            "password must be 1 to {MAX_PASSWORD_BYTES} bytes"
        )));
    }
    Ok(password.to_owned())
}

pub fn terminal_password(prompt: impl FnOnce() -> io::Result<String>) -> Result<String, CliError> {
    let password = prompt().map_err(|_| CliError::NoTerminal)?;
    if password.is_empty() || password.len() > MAX_PASSWORD_BYTES {
        return Err(CliError::Link(format!(
            "password must be 1 to {MAX_PASSWORD_BYTES} bytes"
        )));
    }
    Ok(password)
}

#[allow(clippy::too_many_arguments)]
pub fn link_with<R>(
    file: &ConfigFile,
    args: &LinkArgs,
    resolve: R,
    ask_password: impl FnOnce() -> Result<String, CliError>,
    choose: impl FnOnce(u64) -> Result<Existing, CliError>,
    tty: bool,
    out: &mut (impl Write + Send),
) -> Result<(), CliError>
where
    R: Fn(&str, u16) -> io::Result<Vec<IpAddr>>,
{
    let steps = TrustSteps::unattended();
    link_over(file, args, resolve, steps, ask_password, choose, tty, out)
}

#[allow(clippy::too_many_arguments)]
pub fn link_over<R>(
    file: &ConfigFile,
    args: &LinkArgs,
    resolve: R,
    steps: TrustSteps<'_>,
    ask_password: impl FnOnce() -> Result<String, CliError>,
    choose: impl FnOnce(u64) -> Result<Existing, CliError>,
    tty: bool,
    out: &mut (impl Write + Send),
) -> Result<(), CliError>
where
    R: Fn(&str, u16) -> io::Result<Vec<IpAddr>>,
{
    let mut config = file.load_or_default()?;
    if let Some(cloud) = &config.cloud {
        return Err(CliError::AlreadyLinked(cloud.url.clone()));
    }
    let url = CloudUrl::parse(&args.url)?;
    url.check_transport(resolve)?;
    if !valid_name(&args.name) {
        return Err(CliError::Link(format!(
            "name must be 1 to {MAX_NAME_CHARS} printable characters"
        )));
    }
    // Before the database is opened: refusing the authority must leave nothing behind.
    let public = steps.public.clone();
    let authority = match steps.establish(&url, args.fingerprint) {
        Err(e @ TrustError::Declined) => {
            writeln!(out, "{e}")?;
            return Ok(());
        }
        established => established?,
    };
    let trust = authority.as_ref().map_or(public, CloudTrust::only);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let db = config.db_path()?;
    let mut storage = rt.block_on(open_exclusive(&db))?;
    let existing = if rt.block_on(changes_is_empty(&db))? {
        None
    } else {
        Some(match args.existing {
            Some(choice) => choice,
            None => choose(rt.block_on(storage.pending_count())?)?,
        })
    };
    if existing == Some(Existing::Abort) {
        rt.block_on(storage.close());
        writeln!(out, "link aborted; nothing changed")?;
        return Ok(());
    }
    let password = ask_password()?;
    let issued = request_link(&url, &password, &args.name, &trust)?;
    if !well_formed_device(&issued.token) {
        return Err(CliError::Link("cloud returned a malformed token".into()));
    }
    let link = CloudLink {
        url: url.to_string(),
        token: issued.token,
        token_id: issued.token_id,
        authority,
    };
    let client = SyncClient::with_trust(&link, &trust)?;
    match existing {
        Some(Existing::Merge) => {
            let local = rt.block_on(storage.has_change(marker_id(AGENT_K_MARKER)))?;
            if local && client.marker(AGENT_K_MARKER).map_err(marker_error)? {
                return Err(CliError::Link(format!(
                    "both this device and the cloud ran the agent-k migration; merging would duplicate it. Use --existing replace. Token {} was issued; revoke it in the cloud.",
                    link.token_id
                )));
            }
        }
        Some(Existing::Replace) => {
            storage = rt.block_on(replace_local(storage, &db, now_secs()))?;
        }
        _ => {}
    }
    config.cloud = Some(link.clone());
    file.save(&config)?;
    rt.block_on(bootstrap::run(Arc::new(storage), client, &db, tty, out))?;
    writeln!(
        out,
        "linked as {}; config {}; start the service (hippocampus serve or hippocampus service install)",
        link.token_id,
        file.path().display()
    )?;
    Ok(())
}

pub fn bootstrap_with(
    file: &ConfigFile,
    tty: bool,
    out: &mut (impl Write + Send),
) -> Result<(), CliError> {
    let config = file.load_or_default()?;
    let Some(link) = config.cloud.clone() else {
        return Err(CliError::Sync("not linked".into()));
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let db = config.db_path()?;
    let storage = rt.block_on(open_exclusive(&db))?;
    let client = SyncClient::new(&link)?;
    rt.block_on(bootstrap::run(Arc::new(storage), client, &db, tty, out))
}

fn marker_error(e: crate::sync::client::SyncError) -> CliError {
    CliError::Sync(format!(
        "cannot check the cloud marker: {}",
        super::sync::kind_name(e.kind())
    ))
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub(super) async fn open_exclusive(db: &Path) -> Result<SqliteStorage, CliError> {
    SqliteStorage::open(db).await.map_err(|e| match e {
        StorageError::Locked { .. } => CliError::ServiceRunning,
        e => CliError::Storage(e),
    })
}

fn pre_link_name(db: &Path, secs: i64, ext: &str) -> String {
    let stem = db.file_stem().map_or_else(
        || "hippocampus".into(),
        |s| s.to_string_lossy().into_owned(),
    );
    let ts = chrono::DateTime::from_timestamp_secs(secs)
        .unwrap_or_default()
        .format("%Y%m%dT%H%M%SZ");
    format!("{stem}-pre-link-{ts}.{ext}")
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

async fn replace_local(
    storage: SqliteStorage,
    db: &Path,
    secs: i64,
) -> Result<SqliteStorage, CliError> {
    let dir = match db.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let backups = dir.join("backups");
    let backup_db = backups.join(pre_link_name(db, secs, "db"));
    let backup_blobs = backups.join(pre_link_name(db, secs, "blobs"));
    for target in [&backup_db, &backup_blobs] {
        if target.exists() {
            return Err(CliError::Link(format!(
                "backup {} exists",
                target.display()
            )));
        }
    }
    create_dir(&backups)?;
    storage.backup_to(&backup_db).await?;
    let blobs = BlobStore::beside(db);
    if blobs.root().exists() {
        std::fs::rename(blobs.root(), &backup_blobs)?;
    }
    storage.close().await;
    drop(storage);
    let mut wal = db.as_os_str().to_owned();
    wal.push("-wal");
    let mut shm = db.as_os_str().to_owned();
    shm.push("-shm");
    for path in [db.to_path_buf(), wal.into(), shm.into()] {
        remove_if_present(&path)?;
    }
    SqliteStorage::open(db).await.map_err(|e| match e {
        StorageError::Locked { .. } => CliError::Link(format!(
            "the service started during replace; backup at {}; stop it and run hippocampus cloud link again",
            backup_db.display()
        )),
        e => CliError::Storage(e),
    })
}

fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME_CHARS).contains(&name.chars().count()) && !name.chars().any(char::is_control)
}

fn request_link(
    url: &CloudUrl,
    password: &str,
    name: &str,
    trust: &CloudTrust,
) -> Result<LinkResponse, CliError> {
    let body = serde_json::to_string(&LinkRequest {
        password: password.to_owned(),
        name: name.to_owned(),
    })?;
    let mut response = trust
        .agent(None, REQUEST_TIMEOUT)
        .post(format!("{url}/v1/link"))
        .header("Content-Type", "application/json")
        .send(body)
        .map_err(|e| match TrustError::from(&e) {
            TrustError::Unreachable => CliError::Transport,
            certificate => certificate.into(),
        })?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|_| CliError::Transport)?;
    match status {
        200 => serde_json::from_str(&text)
            .map_err(|_| CliError::Link("cloud returned an unreadable answer".into())),
        401 | 429 => Err(refusal(status, &text)),
        other => Err(CliError::Link(format!("cloud answered {other}"))),
    }
}

/// The 401 and 429 answers of a route that takes the admin password.
pub(super) fn refusal(status: u16, text: &str) -> CliError {
    if status == 401 {
        return CliError::Link("wrong admin password".into());
    }
    let secs = serde_json::from_str::<ErrorBody>(text)
        .ok()
        .and_then(|b| b.retry_after_secs);
    CliError::Link(match secs {
        Some(n) => format!("too many attempts, retry in {n} s"),
        None => "too many attempts, retry later".into(),
    })
}
