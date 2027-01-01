use std::io::{ErrorKind, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::Subcommand;

use super::CliError;
use super::config::ConfigFile;
use crate::schemas::config::Config;
use crate::schemas::{ErrorBody, SyncErrorInfo, SyncErrorKind, SyncNowResponse, SyncStatus};

const STATUS_TIMEOUT: Duration = Duration::from_secs(10);
const NOW_TIMEOUT: Duration = Duration::from_secs(300);

pub const NOT_LINKED: &str = "not linked; run: hippocampus cloud link <url>";
pub const SERVICE_DOWN: &str =
    "service is not running; start it with hippocampus serve or hippocampus service install";
pub const HALTED: &str =
    "the cloud rejected the device token; stop the service and run: hippocampus cloud relink <url>";

#[derive(Debug, Subcommand)]
pub enum SyncCmd {
    /// Show queue size, cursor and the last sync result.
    Status,
    /// Sync with the cloud right now.
    Now,
}

pub fn run(cmd: SyncCmd) -> Result<(), CliError> {
    let config = ConfigFile::default_location()?.load_or_default()?;
    run_with(&config, cmd, epoch_ms, &mut std::io::stdout().lock())
}

fn epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

pub fn service_addr(config: &Config) -> SocketAddr {
    let addr = config.local.addr;
    let ip = match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, addr.port())
}

pub fn run_with(
    config: &Config,
    cmd: SyncCmd,
    now_ms: impl Fn() -> i64,
    out: &mut impl Write,
) -> Result<(), CliError> {
    let addr = service_addr(config);
    let token = config.local.token.as_deref();
    match cmd {
        SyncCmd::Status => {
            let status: SyncStatus = local_request(
                addr,
                token,
                "/v1/sync/status",
                Verb::<()>::Get,
                STATUS_TIMEOUT,
                sync_error,
            )?;
            if !status.linked {
                return Err(CliError::Sync(NOT_LINKED.into()));
            }
            write!(out, "{}", render_status(&status, now_ms()))?;
            halted_result(&status)
        }
        SyncCmd::Now => {
            let reply: SyncNowResponse = local_request(
                addr,
                token,
                "/v1/sync/now",
                Verb::<()>::Post(None),
                NOW_TIMEOUT,
                sync_error,
            )?;
            if let Some(report) = reply.report {
                writeln!(
                    out,
                    "pushed {}, pulled {} (applied {}, duplicates {})",
                    report.pushed, report.pulled, report.applied, report.duplicates
                )?;
            }
            write!(out, "{}", render_status(&reply.status, now_ms()))?;
            if let Some(error) = reply.error {
                halted_result(&reply.status)?;
                return Err(CliError::Sync(format!(
                    "sync failed: {}",
                    kind_name(error.kind)
                )));
            }
            Ok(())
        }
    }
}

fn halted_result(status: &SyncStatus) -> Result<(), CliError> {
    if status.halted {
        return Err(CliError::Sync(HALTED.into()));
    }
    Ok(())
}

pub(super) enum Verb<'a, B> {
    Get,
    Post(Option<&'a B>),
    Put(&'a B),
}

pub(super) fn local_call<B: serde::Serialize>(
    addr: SocketAddr,
    token: Option<&str>,
    path: &str,
    verb: Verb<'_, B>,
    query: &[(&str, &str)],
    timeout: Duration,
) -> Result<(u16, String), ureq::Error> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .build()
        .into();
    let url = format!("http://{addr}{path}");
    let bearer = token.map(|t| format!("Bearer {t}"));
    let encode = |body: &B| serde_json::to_vec(body).map_err(|e| ureq::Error::Other(Box::new(e)));
    let sent = match verb {
        Verb::Get => {
            let mut req = agent.get(&url).query_pairs(query.iter().copied());
            if let Some(b) = &bearer {
                req = req.header("Authorization", b);
            }
            req.call()
        }
        Verb::Post(body) => {
            let mut req = agent.post(&url).query_pairs(query.iter().copied());
            if let Some(b) = &bearer {
                req = req.header("Authorization", b);
            }
            match body {
                Some(body) => req
                    .header("Content-Type", "application/json")
                    .send(encode(body)?),
                None => req.send_empty(),
            }
        }
        Verb::Put(body) => {
            let mut req = agent.put(&url).query_pairs(query.iter().copied());
            if let Some(b) = &bearer {
                req = req.header("Authorization", b);
            }
            req.header("Content-Type", "application/json")
                .send(encode(body)?)
        }
    };
    let mut response = sent?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string()?;
    Ok((status, text))
}

pub(super) fn local_request<B: serde::Serialize, T: serde::de::DeserializeOwned>(
    addr: SocketAddr,
    token: Option<&str>,
    path: &str,
    verb: Verb<'_, B>,
    timeout: Duration,
    on_error: fn(u16, &str) -> CliError,
) -> Result<T, CliError> {
    let (status, text) = local_call(addr, token, path, verb, &[], timeout)
        .map_err(|e| CliError::Sync(transport_message(&e)))?;
    match status {
        200 => serde_json::from_str(&text)
            .map_err(|_| CliError::Sync("the service answer is unreadable".into())),
        401 => Err(CliError::Sync(
            "the service rejected the local token; check local.token in the config".into(),
        )),
        other => Err(on_error(other, &text)),
    }
}

fn sync_error(status: u16, text: &str) -> CliError {
    match status {
        409 if is_not_linked(text) => CliError::Sync(NOT_LINKED.into()),
        other => CliError::Sync(format!("the service answered {other}")),
    }
}

fn is_not_linked(text: &str) -> bool {
    serde_json::from_str::<ErrorBody>(text).is_ok_and(|b| b.error == "not_linked")
}

pub(super) fn is_down(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::ConnectionFailed => true,
        ureq::Error::Io(e) => e.kind() == ErrorKind::ConnectionRefused,
        _ => false,
    }
}

fn transport_message(error: &ureq::Error) -> String {
    if is_down(error) {
        SERVICE_DOWN.into()
    } else {
        "cannot talk to the service".into()
    }
}

pub fn kind_name(kind: SyncErrorKind) -> &'static str {
    match kind {
        SyncErrorKind::Transport => "transport",
        SyncErrorKind::Unreachable => "unreachable",
        SyncErrorKind::Unauthorized => "unauthorized",
        SyncErrorKind::Rejected => "rejected",
        SyncErrorKind::TooLarge => "too_large",
        SyncErrorKind::Unsupported => "unsupported",
        SyncErrorKind::Protocol => "protocol",
        SyncErrorKind::Apply => "apply",
        SyncErrorKind::Storage => "storage",
        SyncErrorKind::Certificate => "certificate",
    }
}

fn span(secs: i64) -> String {
    match secs {
        0..120 => format!("{secs} s"),
        120..7200 => format!("{} min", secs / 60),
        _ => format!("{} h", secs / 3600),
    }
}

fn ago(now_ms: i64, at_ms: i64) -> String {
    format!("{} ago", span((now_ms - at_ms).max(0) / 1000))
}

fn describe_error(error: &SyncErrorInfo, now_ms: i64) -> String {
    let status = error
        .status
        .map(|s| format!(" (http {s})"))
        .unwrap_or_default();
    format!(
        "{}{status}, {}",
        kind_name(error.kind),
        ago(now_ms, error.at_ms)
    )
}

pub fn render_not_linked() -> &'static str {
    NOT_LINKED
}

pub fn render_status(status: &SyncStatus, now_ms: i64) -> String {
    let url = status.url.as_deref().unwrap_or("-");
    let last_ok = status
        .last_success_ms
        .map_or("never".to_owned(), |at| ago(now_ms, at));
    let last_error = status
        .last_error
        .as_ref()
        .map_or("none".to_owned(), |e| describe_error(e, now_ms));
    let advice: String = status
        .last_error
        .iter()
        .flat_map(|e| e.kind.advice())
        .map(|line| format!("            {line}\n"))
        .collect();
    let next =
        status
            .next_attempt_ms
            .map_or("none".to_owned(), |at| match (at - now_ms).max(0) / 1000 {
                0 => "now".to_owned(),
                secs => format!("in {}", span(secs)),
            });
    let blobs = match status.blobs_missing {
        0 => String::new(),
        n => format!("blobs missing  {n}\n"),
    };
    format!(
        "cloud       {url}\npending     {}\ncursor      {}\nlast ok     {last_ok}\nlast error  {last_error}\n{advice}next try    {next}\n{blobs}",
        status.pending, status.cursor
    )
}
