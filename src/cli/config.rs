use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use chrono_tz::Tz;
use clap::{Subcommand, ValueEnum};

use super::CliError;
use super::snippet::mcp_snippet;
use crate::api::auth::{generate_token, well_formed};
use crate::domain::{CloudUrl, well_formed_device};
use crate::schemas::config::Config;
use crate::storage::sqlite::{create_dir, private_open};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("no config directory found")]
    NoConfigDir,
    #[error("no data directory found, set db and model_dir in the config")]
    NoDataDir,
    #[error("i/o error at {path}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("config file {path} is invalid; fix or remove it")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("unknown timezone {0:?}; use an IANA name such as Europe/Madrid (case-sensitive)")]
    Timezone(String),
    #[error("invalid address {0:?}; use ip:port such as 127.0.0.1:7473")]
    Addr(String),
    #[error("local.auth takes `token` (new token) or `off`")]
    AuthValue,
    #[error(
        "{0} is not a loopback address; enable a token first: hippocampus config set local.auth token"
    )]
    NeedsToken(SocketAddr),
    #[error(
        "local.token in the config is malformed; replace it: hippocampus config set local.auth token"
    )]
    BadToken,
    #[error("cloud.url in the config is invalid; fix or remove the cloud section")]
    BadCloudUrl,
    #[error("cloud.token in the config is malformed; fix or remove the cloud section")]
    BadCloudToken,
    #[error("cloud.authority needs an https:// cloud.url; fix or remove the cloud section")]
    AuthorityWithoutTls,
    #[error("cannot generate a token: {0}")]
    Random(getrandom::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ConfigKey {
    Timezone,
    #[value(name = "local.addr")]
    LocalAddr,
    #[value(name = "local.auth")]
    LocalAuth,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCmd {
    /// Set a configuration value.
    Set { key: ConfigKey, value: String },
}

impl Config {
    pub fn check(&self) -> Result<(), ConfigError> {
        if let Some(tz) = &self.timezone {
            parse_tz(tz)?;
        }
        if let Some(token) = &self.local.token
            && !well_formed(token)
        {
            return Err(ConfigError::BadToken);
        }
        let addr = self.local.addr;
        if !addr.ip().is_loopback() && self.local.token.is_none() {
            return Err(ConfigError::NeedsToken(addr));
        }
        if let Some(cloud) = &self.cloud {
            let url = CloudUrl::parse(&cloud.url).map_err(|_| ConfigError::BadCloudUrl)?;
            if cloud.authority.is_some() && !url.is_https() {
                return Err(ConfigError::AuthorityWithoutTls);
            }
            if !well_formed_device(&cloud.token) {
                return Err(ConfigError::BadCloudToken);
            }
        }
        Ok(())
    }

    pub fn set(&mut self, key: ConfigKey, value: &str) -> Result<Option<String>, ConfigError> {
        match key {
            ConfigKey::Timezone => {
                self.timezone = Some(parse_tz(value.trim())?.name().to_owned());
            }
            ConfigKey::LocalAddr => {
                let addr: SocketAddr = value
                    .trim()
                    .parse()
                    .ok()
                    .filter(|a: &SocketAddr| a.port() != 0)
                    .ok_or_else(|| ConfigError::Addr(value.to_owned()))?;
                if !addr.ip().is_loopback() && self.local.token.is_none() {
                    return Err(ConfigError::NeedsToken(addr));
                }
                self.local.addr = addr;
            }
            ConfigKey::LocalAuth => match value.trim() {
                "token" => {
                    let token = generate_token().map_err(ConfigError::Random)?;
                    self.local.token = Some(token.clone());
                    return Ok(Some(token));
                }
                "off" => {
                    if !self.local.addr.ip().is_loopback() {
                        return Err(ConfigError::NeedsToken(self.local.addr));
                    }
                    self.local.token = None;
                }
                _ => return Err(ConfigError::AuthValue),
            },
        }
        Ok(None)
    }

    pub fn db_path(&self) -> Result<PathBuf, ConfigError> {
        self.db
            .clone()
            .map_or_else(|| default_data_path("hippocampus.db"), Ok)
    }

    pub fn model_dir_path(&self) -> Result<PathBuf, ConfigError> {
        self.model_dir
            .clone()
            .map_or_else(|| default_data_path("model"), Ok)
    }
}

fn parse_tz(name: &str) -> Result<Tz, ConfigError> {
    name.parse()
        .map_err(|_| ConfigError::Timezone(name.to_owned()))
}

fn default_data_path(leaf: &str) -> Result<PathBuf, ConfigError> {
    dirs::data_local_dir()
        .map(|dir| dir.join("hippocampus").join(leaf))
        .ok_or(ConfigError::NoDataDir)
}

pub fn default_model_dir(file: &ConfigFile) -> Result<PathBuf, ConfigError> {
    file.load_or_default()?.model_dir_path()
}

pub struct ConfigFile {
    path: PathBuf,
}

impl ConfigFile {
    pub fn default_location() -> Result<Self, ConfigError> {
        dirs::config_local_dir()
            .map(|dir| Self::at(dir.join("hippocampus").join("config.json")))
            .ok_or(ConfigError::NoConfigDir)
    }

    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> Result<Option<Config>, ConfigError> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(self.io(&self.path, source)),
        };
        let config: Config =
            serde_json::from_slice(&bytes).map_err(|source| ConfigError::Parse {
                path: self.path.clone(),
                source,
            })?;
        config.check()?;
        Ok(Some(config))
    }

    pub fn load_or_default(&self) -> Result<Config, ConfigError> {
        Ok(self.load()?.unwrap_or_default())
    }

    pub fn save(&self, config: &Config) -> Result<(), ConfigError> {
        config.check()?;
        let mut bytes = serde_json::to_vec_pretty(config).map_err(|source| ConfigError::Parse {
            path: self.path.clone(),
            source,
        })?;
        bytes.push(b'\n');
        if let Some(dir) = self.path.parent() {
            create_dir(dir).map_err(|e| self.io(dir, e))?;
        }
        write_private_file(&self.path, &bytes).map_err(|e| self.io(&self.path, e))
    }

    fn io(&self, path: &Path, source: std::io::Error) -> ConfigError {
        ConfigError::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}

pub(crate) fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.to_path_buf().into_os_string();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    match fs::remove_file(&tmp) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    private_open(OpenOptions::new().write(true).create_new(true))
        .open(&tmp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
}

pub fn run(cmd: ConfigCmd) -> Result<(), CliError> {
    let file = ConfigFile::default_location()?;
    run_with(&file, cmd, &mut std::io::stdout().lock())
}

pub fn run_with(file: &ConfigFile, cmd: ConfigCmd, out: &mut impl Write) -> Result<(), CliError> {
    let ConfigCmd::Set { key, value } = cmd;
    let mut config = file.load_or_default()?;
    let token = config.set(key, &value)?;
    file.save(&config)?;
    match key {
        ConfigKey::Timezone => writeln!(
            out,
            "timezone = {}",
            config.timezone.as_deref().unwrap_or_default()
        )?,
        ConfigKey::LocalAddr => {
            writeln!(out, "local.addr = {}", config.local.addr)?;
            if !config.local.addr.ip().is_loopback() {
                writeln!(
                    out,
                    "warning: reachable from your network; every request needs the token"
                )?;
            }
        }
        ConfigKey::LocalAuth => match token {
            Some(token) => {
                writeln!(out, "local.auth = token\n{token}\n")?;
                write!(out, "{}", mcp_snippet(config.local.addr, Some(&token)))?;
            }
            None => writeln!(out, "local.auth = off")?,
        },
    }
    writeln!(
        out,
        "applies on next start; if the service is installed, run: hippocampus service install"
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(
        config: &mut Config,
        key: ConfigKey,
        value: &str,
    ) -> Result<Option<String>, ConfigError> {
        config.set(key, value)
    }

    fn with_token() -> Config {
        let mut config = Config::default();
        set(&mut config, ConfigKey::LocalAuth, "token").unwrap();
        config
    }

    #[test]
    fn default_model_dir_follows_config_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = ConfigFile::at(dir.path().join("config.json"));
        assert!(
            default_model_dir(&file)
                .unwrap()
                .ends_with("hippocampus/model")
        );
        let config = Config {
            model_dir: Some(dir.path().join("m")),
            ..Config::default()
        };
        file.save(&config).unwrap();
        assert_eq!(default_model_dir(&file).unwrap(), dir.path().join("m"));
    }

    #[test]
    fn timezone_is_validated_case_sensitively() {
        let mut config = Config::default();
        set(&mut config, ConfigKey::Timezone, "Europe/Madrid").unwrap();
        assert_eq!(config.timezone.as_deref(), Some("Europe/Madrid"));
        for bad in ["europe/madrid", "Mars/Base", ""] {
            assert!(matches!(
                set(&mut config, ConfigKey::Timezone, bad),
                Err(ConfigError::Timezone(_))
            ));
        }
    }

    #[test]
    fn addr_rules() {
        let mut config = Config::default();
        set(&mut config, ConfigKey::LocalAddr, "127.0.0.1:8000").unwrap();
        assert_eq!(config.local.addr.port(), 8000);
        assert!(matches!(
            set(&mut config, ConfigKey::LocalAddr, "0.0.0.0:7473"),
            Err(ConfigError::NeedsToken(_))
        ));
        for bad in ["127.0.0.1:0", "nonsense"] {
            assert!(matches!(
                set(&mut config, ConfigKey::LocalAddr, bad),
                Err(ConfigError::Addr(_))
            ));
        }
        let mut config = with_token();
        set(&mut config, ConfigKey::LocalAddr, "0.0.0.0:7473").unwrap();
    }

    #[test]
    fn auth_token_rotates_and_off_clears() {
        let mut config = Config::default();
        let first = set(&mut config, ConfigKey::LocalAuth, "token")
            .unwrap()
            .unwrap();
        assert_eq!(config.local.token.as_deref(), Some(first.as_str()));
        let second = set(&mut config, ConfigKey::LocalAuth, "token")
            .unwrap()
            .unwrap();
        assert_ne!(first, second);
        set(&mut config, ConfigKey::LocalAuth, "off").unwrap();
        assert!(config.local.token.is_none());
        assert!(matches!(
            set(&mut config, ConfigKey::LocalAuth, "maybe"),
            Err(ConfigError::AuthValue)
        ));
    }

    #[test]
    fn auth_off_refused_while_non_loopback() {
        let mut config = with_token();
        set(&mut config, ConfigKey::LocalAddr, "0.0.0.0:7473").unwrap();
        assert!(matches!(
            set(&mut config, ConfigKey::LocalAuth, "off"),
            Err(ConfigError::NeedsToken(_))
        ));
        assert!(config.local.token.is_some());
    }

    #[test]
    fn check_rejects_malformed_token() {
        let mut config = Config::default();
        config.local.token = Some("hpl_short".into());
        assert!(matches!(config.check(), Err(ConfigError::BadToken)));
    }

    #[test]
    fn missing_file_loads_none_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let file = ConfigFile::at(dir.path().join("hippocampus").join("config.json"));
        assert!(file.load().unwrap().is_none());
        let config = with_token();
        file.save(&config).unwrap();
        assert_eq!(file.load().unwrap(), Some(config));
        assert!(!dir.path().join("hippocampus/config.json.tmp").exists());
    }

    #[cfg(unix)]
    #[test]
    fn save_is_private_even_over_a_wide_file_and_stale_temp() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cfg").join("config.json");
        let file = ConfigFile::at(&path);
        file.save(&Config::default()).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(path.with_extension("json.tmp"), b"stale").unwrap();
        file.save(&Config::default()).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[cfg(unix)]
    #[test]
    fn write_private_file_narrows_a_wide_file_and_drops_stale_temp() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.json");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(dir.path().join("out.json.tmp"), b"stale").unwrap();
        write_private_file(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(!dir.path().join("out.json.tmp").exists());
    }

    #[test]
    fn invalid_json_is_a_parse_error_and_file_is_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, br#"{"local":{"addr":5}}"#).unwrap();
        let file = ConfigFile::at(&path);
        assert!(matches!(file.load(), Err(ConfigError::Parse { .. })));
        assert!(matches!(
            file.load_or_default(),
            Err(ConfigError::Parse { .. })
        ));
        assert_eq!(fs::read(&path).unwrap(), br#"{"local":{"addr":5}}"#);
    }

    #[test]
    fn save_refuses_invalid_config_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut config = Config::default();
        config.local.addr = "0.0.0.0:7473".parse().unwrap();
        assert!(matches!(
            ConfigFile::at(&path).save(&config),
            Err(ConfigError::NeedsToken(_))
        ));
        assert!(!path.exists());
    }

    #[test]
    fn run_with_prints_token_snippet_and_restart_note() {
        let dir = tempfile::tempdir().unwrap();
        let file = ConfigFile::at(dir.path().join("config.json"));
        let mut out = Vec::new();
        run_with(
            &file,
            ConfigCmd::Set {
                key: ConfigKey::LocalAuth,
                value: "token".into(),
            },
            &mut out,
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        let token = file.load().unwrap().unwrap().local.token.unwrap();
        assert!(out.contains(&token));
        assert!(out.contains(&format!("Authorization: Bearer {token}")));
        assert!(out.contains("hippocampus service install"));

        let mut out = Vec::new();
        run_with(
            &file,
            ConfigCmd::Set {
                key: ConfigKey::Timezone,
                value: "Europe/Madrid".into(),
            },
            &mut out,
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("timezone = Europe/Madrid"));
        assert!(out.contains("applies on next start"));
    }
}
