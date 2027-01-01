use std::io::{self, Write};
use std::net::IpAddr;
use std::path::PathBuf;

use clap::Args;

use super::CliError;
use super::cloud::{REQUEST_TIMEOUT, open_exclusive, refusal};
use super::config::ConfigFile;
use super::sync::NOT_LINKED;
use crate::domain::{CloudUrl, Fingerprint, well_formed_device};
use crate::schemas::config::{CloudLink, Config};
use crate::schemas::{LinkResponse, RelinkRequest};
use crate::storage::Storage;
use crate::sync::first_contact::{TrustError, TrustSteps};
use crate::sync::trust::CloudTrust;

#[derive(Debug, Args)]
pub struct RelinkArgs {
    /// New cloud address such as https://cloud.lan:7474.
    pub url: String,
    /// Read the admin password from one line of stdin instead of prompting.
    #[arg(long)]
    pub password_stdin: bool,
    /// SHA-256 of the cloud's authority, as its log shows it; nothing is asked.
    #[arg(long)]
    pub fingerprint: Option<Fingerprint>,
}

#[derive(Debug, thiserror::Error)]
pub enum RelinkFailure {
    #[error("the local database {} is missing; nothing changed", .0.display())]
    NoDatabase(PathBuf),
    #[error("this cloud does not know this device; nothing changed")]
    UnknownToken,
    #[error(
        "the cloud cannot relink: update it to v1.4.0 or later, or check the address; nothing changed"
    )]
    OldCloud,
    #[error("cloud answered {0}; nothing changed")]
    Refused(u16),
    #[error("{0}; the cloud may have replaced this device's token: run the same command again")]
    Uncertain(&'static str),
}

pub fn relink_over<R>(
    file: &ConfigFile,
    args: &RelinkArgs,
    resolve: R,
    steps: TrustSteps<'_>,
    ask_password: impl FnOnce() -> Result<String, CliError>,
    out: &mut impl Write,
) -> Result<(), CliError>
where
    R: Fn(&str, u16) -> io::Result<Vec<IpAddr>>,
{
    let config = file.load_or_default()?;
    linked(&config)?;
    let url = CloudUrl::parse(&args.url)?;
    let db = config.db_path()?;
    // Before `open`, which would create an empty one.
    if !db.try_exists()? {
        return Err(RelinkFailure::NoDatabase(db).into());
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let storage = rt.block_on(open_exclusive(&db))?;
    let mut config = file.load_or_default()?;
    let old = linked(&config)?.clone();
    url.check_transport(&resolve)?;
    let public = steps.public.clone();
    let authority = match steps.establish(&url, args.fingerprint) {
        Err(TrustError::Declined) => {
            writeln!(out, "relink aborted; nothing changed")?;
            return Ok(());
        }
        established => established?,
    };
    if CloudUrl::parse(&old.url)?.is_https() && !url.is_https() {
        writeln!(
            out,
            "warning: {url} is not encrypted; the admin password and the new token will travel in clear"
        )?;
        out.flush()?;
    }
    let password = ask_password()?;
    // The name may resolve elsewhere after a long wait at the question.
    url.check_transport(&resolve)?;
    let request = RelinkRequest {
        password,
        token: old.token,
        device_id: storage.device_id().to_owned(),
    };
    let trust = authority.as_ref().map_or(public, CloudTrust::only);
    let issued = request_relink(&url, &request, &trust)?;
    if !well_formed_device(&issued.token) {
        return Err(RelinkFailure::Uncertain("cloud returned a malformed token").into());
    }
    let token_id = issued.token_id;
    config.cloud = Some(CloudLink {
        url: url.to_string(),
        token: issued.token,
        token_id,
        authority,
    });
    file.save(&config)
        .map_err(|_| RelinkFailure::Uncertain("cannot save the configuration"))?;
    rt.block_on(storage.close());
    writeln!(
        out,
        "relinked as {token_id}; config {}; start the service (hippocampus serve or hippocampus service install)",
        file.path().display()
    )?;
    Ok(())
}

fn linked(config: &Config) -> Result<&CloudLink, CliError> {
    config
        .cloud
        .as_ref()
        .ok_or_else(|| CliError::Sync(NOT_LINKED.into()))
}

/// The cloud commits before it answers: only a definite refusal means nothing changed.
fn request_relink(
    url: &CloudUrl,
    request: &RelinkRequest,
    trust: &CloudTrust,
) -> Result<LinkResponse, CliError> {
    let body = serde_json::to_string(request)?;
    let mut response = trust
        .agent(None, REQUEST_TIMEOUT)
        .post(format!("{url}/v1/relink"))
        .header("Content-Type", "application/json")
        .send(body)
        .map_err(|e| match TrustError::from(&e) {
            TrustError::Unreachable => RelinkFailure::Uncertain("no answer from the cloud").into(),
            certificate => CliError::from(certificate),
        })?;
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string();
    let unreadable = || RelinkFailure::Uncertain("cloud returned an unreadable answer").into();
    match status {
        200 => text
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .ok_or_else(unreadable),
        401 | 429 => Err(refusal(status, &text.unwrap_or_default())),
        404 => Err(RelinkFailure::OldCloud.into()),
        409 => Err(RelinkFailure::UnknownToken.into()),
        400..500 => Err(RelinkFailure::Refused(status).into()),
        _ => Err(RelinkFailure::Uncertain("cloud failed").into()),
    }
}
