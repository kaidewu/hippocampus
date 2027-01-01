use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rustls::ServerConfig;
use time::OffsetDateTime;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::CliError;
use super::own_cert::{OwnCertArgs, OwnCertFiles, OwnCertificate, OwnSetting};
use crate::api::tls::server_config;
use crate::domain::{AuthorityCert, TlsHost, TlsHostError};
use crate::services::{AuthorityError, CertificateAuthority};
use crate::storage::sqlite::create_dir;

pub(super) const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug)]
pub struct TlsSettings {
    pub hosts: BTreeSet<TlsHost>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum TlsSettingsError {
    #[error("--tls / HIPPOCAMPUS_TLS must be true, 1, false or 0, not {0:?}")]
    Switch(String),
    #[error(
        "--tls-host / HIPPOCAMPUS_TLS_HOSTS is set without --tls / HIPPOCAMPUS_TLS; turn TLS on, or set it to false"
    )]
    HostsWithoutSwitch,
    #[error("{0} is set without --tls / HIPPOCAMPUS_TLS; turn TLS on, or set it to false")]
    FilesWithoutSwitch(OwnSetting),
    #[error(
        "--tls / HIPPOCAMPUS_TLS needs at least one --tls-host / HIPPOCAMPUS_TLS_HOSTS, or your own certificate with --tls-cert / HIPPOCAMPUS_TLS_CERT"
    )]
    NoHosts,
    #[error("--tls-cert / HIPPOCAMPUS_TLS_CERT is set without --tls-key / HIPPOCAMPUS_TLS_KEY")]
    CertificateWithoutKey,
    #[error("--tls-key / HIPPOCAMPUS_TLS_KEY is set without --tls-cert / HIPPOCAMPUS_TLS_CERT")]
    KeyWithoutCertificate,
    #[error(
        "--tls-authority / HIPPOCAMPUS_TLS_AUTHORITY is set without --tls-cert / HIPPOCAMPUS_TLS_CERT"
    )]
    AuthorityWithoutCertificate,
    #[error(
        "{0} cannot be used with --tls-host / HIPPOCAMPUS_TLS_HOSTS: your own certificate already names its hosts"
    )]
    FilesWithHosts(OwnSetting),
    // The value is not repeated: it may be a key.
    #[error("{0} must be the path of a file, not its contents")]
    NotAPath(OwnSetting),
    #[error(
        "--tls / HIPPOCAMPUS_TLS, --tls-host / HIPPOCAMPUS_TLS_HOSTS, --tls-cert / HIPPOCAMPUS_TLS_CERT, --tls-key / HIPPOCAMPUS_TLS_KEY and --tls-authority / HIPPOCAMPUS_TLS_AUTHORITY need --cloud"
    )]
    NotCloud,
    #[error("--tls-host / HIPPOCAMPUS_TLS_HOSTS: {0}")]
    Host(#[from] TlsHostError),
}

/// Where the served certificate comes from.
#[derive(Debug)]
pub enum TlsMode {
    Generated(TlsSettings),
    Own(OwnCertFiles),
}

impl TlsMode {
    /// `None` is plain HTTP. Anything ambiguous is an error, never plain HTTP.
    pub fn resolve(
        switch: Option<&str>,
        hosts: &[String],
        own: &OwnCertArgs,
    ) -> Result<Option<Self>, TlsSettingsError> {
        let hosts = named(hosts);
        let on = parse_switch(switch)?;
        if on == Some(false) {
            return Ok(None);
        }
        let certificate = set(&own.tls_cert);
        let key = set(&own.tls_key);
        let authority = set(&own.tls_authority);
        let first_file = [
            (certificate, OwnSetting::Certificate),
            (key, OwnSetting::Key),
            (authority, OwnSetting::Authority),
        ]
        .into_iter()
        .find_map(|(value, setting)| value.map(|_| setting));
        if on.is_none() {
            return match first_file {
                Some(setting) => Err(TlsSettingsError::FilesWithoutSwitch(setting)),
                None if hosts.is_empty() => Ok(None),
                None => Err(TlsSettingsError::HostsWithoutSwitch),
            };
        }
        let Some(first_file) = first_file else {
            if hosts.is_empty() {
                return Err(TlsSettingsError::NoHosts);
            }
            let hosts = hosts
                .iter()
                .map(|host| TlsHost::parse(host))
                .collect::<Result<_, _>>()?;
            return Ok(Some(Self::Generated(TlsSettings { hosts })));
        };
        if !hosts.is_empty() {
            return Err(TlsSettingsError::FilesWithHosts(first_file));
        }
        match (certificate, key) {
            (Some(certificate), Some(key)) => Ok(Some(Self::Own(OwnCertFiles {
                certificate: path(certificate, OwnSetting::Certificate)?,
                key: path(key, OwnSetting::Key)?,
                authority: authority
                    .map(|value| path(value, OwnSetting::Authority))
                    .transpose()?,
            }))),
            (Some(_), None) => Err(TlsSettingsError::CertificateWithoutKey),
            (None, Some(_)) => Err(TlsSettingsError::KeyWithoutCertificate),
            (None, None) => Err(TlsSettingsError::AuthorityWithoutCertificate),
        }
    }

    /// Only the cloud serves TLS.
    pub(super) fn refuse_without_cloud(
        switch: Option<&str>,
        hosts: &[String],
        own: &OwnCertArgs,
    ) -> Result<(), TlsSettingsError> {
        let files = [&own.tls_cert, &own.tls_key, &own.tls_authority];
        if parse_switch(switch)? == Some(true)
            || !named(hosts).is_empty()
            || files.into_iter().any(|file| set(file).is_some())
        {
            return Err(TlsSettingsError::NotCloud);
        }
        Ok(())
    }
}

/// An empty value is not set.
fn set(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

fn path(value: &str, setting: OwnSetting) -> Result<PathBuf, TlsSettingsError> {
    if value.contains('\n') || value.starts_with("-----BEGIN") {
        return Err(TlsSettingsError::NotAPath(setting));
    }
    Ok(PathBuf::from(value))
}

fn parse_switch(raw: Option<&str>) -> Result<Option<bool>, TlsSettingsError> {
    match raw {
        None | Some("") => Ok(None),
        Some("true" | "1") => Ok(Some(true)),
        Some("false" | "0") => Ok(Some(false)),
        Some(other) => Err(TlsSettingsError::Switch(other.to_owned())),
    }
}

/// An empty environment variable arrives as one empty entry.
fn named(hosts: &[String]) -> &[String] {
    match hosts {
        [only] if only.is_empty() => &[],
        _ => hosts,
    }
}

/// The authority and the server configuration made from its current certificate.
pub struct CloudTls {
    authority: CertificateAuthority,
    config: watch::Sender<Arc<ServerConfig>>,
}

impl CloudTls {
    pub fn open(
        data_dir: &Path,
        settings: &TlsSettings,
        now: OffsetDateTime,
    ) -> Result<Self, CliError> {
        let authority = CertificateAuthority::open(data_dir, &settings.hosts, now)?;
        let (config, _) = watch::channel(server_config(authority.identity())?);
        tracing::info!(
            authority = if authority.created() { "created" } else { "loaded" },
            fingerprint = %authority.fingerprint(),
            "tls on"
        );
        Ok(Self { authority, config })
    }

    /// Start-up: creates the data directory, opens the authority and renews what is due.
    pub(super) fn start(data_dir: &Path, settings: &TlsSettings) -> Result<Self, CliError> {
        create_dir(data_dir).map_err(|source| AuthorityError::Io {
            path: data_dir.to_owned(),
            source,
        })?;
        let now = OffsetDateTime::now_utc();
        let mut tls = Self::open(data_dir, settings, now)?;
        tls.check(now);
        Ok(tls)
    }

    pub fn config(&self) -> watch::Receiver<Arc<ServerConfig>> {
        self.config.subscribe()
    }

    /// Renews the certificate when due. A failure keeps the current one.
    pub fn check(&mut self, now: OffsetDateTime) {
        match self.authority.check(now) {
            Ok(false) => {}
            Ok(true) => match server_config(self.authority.identity()) {
                // `send` would drop the value while nothing is subscribed.
                Ok(config) => {
                    self.config.send_replace(config);
                    tracing::info!("tls certificate renewed");
                }
                Err(error) => tracing::warn!(%error, "tls certificate not renewed"),
            },
            Err(error) => tracing::warn!(%error, "tls certificate not renewed"),
        }
    }

    pub fn spawn(mut self, every: Duration, shutdown: CancellationToken) -> JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = shutdown.cancelled() => break,
                    () = tokio::time::sleep(every) => self.check(OffsetDateTime::now_utc()),
                }
            }
        })
    }
}

/// What the listener needs, from either mode.
pub struct ServedTls {
    pub config: watch::Receiver<Arc<ServerConfig>>,
    pub authority: Option<AuthorityCert>,
    pub renewal: Option<CloudTls>,
}

impl ServedTls {
    /// The own mode leaves `data_dir`, and any generated chain in it, alone.
    pub(super) fn start(data_dir: &Path, mode: &TlsMode) -> Result<Self, CliError> {
        match mode {
            TlsMode::Generated(settings) => {
                let tls = CloudTls::start(data_dir, settings)?;
                Ok(Self {
                    config: tls.config(),
                    authority: Some(tls.authority.root().clone()),
                    renewal: Some(tls),
                })
            }
            TlsMode::Own(files) => {
                let own = OwnCertificate::open(files, OffsetDateTime::now_utc())?;
                let (_, config) = watch::channel(server_config(&own.identity)?);
                match &own.authority {
                    Some(authority) => tracing::info!(
                        authority = "own",
                        fingerprint = %authority.fingerprint(),
                        "tls on"
                    ),
                    None => tracing::info!(
                        authority = "public",
                        "tls on; devices accept the certificate only if a public authority signed it"
                    ),
                }
                Ok(Self {
                    config,
                    authority: own.authority,
                    renewal: None,
                })
            }
        }
    }
}
