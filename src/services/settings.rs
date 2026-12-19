use std::sync::{Mutex, PoisonError};

use crate::api::auth::TokenDigest;
use crate::cli::config::{ConfigError, ConfigFile, ConfigKey};
use crate::schemas::config::Config;
use crate::schemas::{CONFIG_V, ConfigSet, ConfigSetResponse, ConfigView, SettingKey};

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("unsupported version")]
    Unsupported,
    #[error(transparent)]
    Config(#[from] ConfigError),
}

pub struct SettingsService {
    file: ConfigFile,
    boot_token: Option<TokenDigest>,
    lock: Mutex<()>,
}

impl SettingsService {
    pub fn new(file: ConfigFile, boot_token: Option<TokenDigest>) -> Self {
        Self {
            file,
            boot_token,
            lock: Mutex::new(()),
        }
    }

    pub fn view(&self) -> Result<ConfigView, SettingsError> {
        Ok(self.render(&self.file.load_or_default()?))
    }

    pub fn set(&self, request: ConfigSet) -> Result<ConfigSetResponse, SettingsError> {
        if request.v != CONFIG_V {
            return Err(SettingsError::Unsupported);
        }
        let _guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        let mut config = self.file.load_or_default()?;
        let key = match request.key {
            SettingKey::Timezone => ConfigKey::Timezone,
            SettingKey::LocalAuth => ConfigKey::LocalAuth,
        };
        let token = config.set(key, &request.value)?;
        self.file.save(&config)?;
        Ok(ConfigSetResponse {
            v: CONFIG_V,
            view: self.render(&config),
            token,
        })
    }

    fn render(&self, config: &Config) -> ConfigView {
        let restart_needed = match (&config.local.token, &self.boot_token) {
            (None, None) => false,
            (Some(saved), Some(boot)) => !boot.matches(saved),
            _ => true,
        };
        ConfigView {
            v: CONFIG_V,
            timezone: config.timezone.clone(),
            auth: config.local.token.is_some(),
            addr: config.local.addr.to_string(),
            restart_needed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::auth::generate_token;

    fn service(boot: Option<TokenDigest>) -> (tempfile::TempDir, SettingsService) {
        let dir = tempfile::TempDir::new().unwrap();
        let file = ConfigFile::at(dir.path().join("config.json"));
        (dir, SettingsService::new(file, boot))
    }

    fn set(key: SettingKey, value: &str) -> ConfigSet {
        ConfigSet {
            v: CONFIG_V,
            key,
            value: value.to_owned(),
        }
    }

    #[test]
    fn set_timezone_persists() {
        let (dir, svc) = service(None);
        let done = svc.set(set(SettingKey::Timezone, "Europe/Madrid")).unwrap();
        assert_eq!(done.view.timezone.as_deref(), Some("Europe/Madrid"));
        let again = SettingsService::new(ConfigFile::at(dir.path().join("config.json")), None);
        assert_eq!(
            again.view().unwrap().timezone.as_deref(),
            Some("Europe/Madrid")
        );
    }

    #[test]
    fn invalid_timezone_rejected_file_unchanged() {
        let (dir, svc) = service(None);
        svc.set(set(SettingKey::Timezone, "Europe/Madrid")).unwrap();
        let path = dir.path().join("config.json");
        let before = std::fs::read(&path).unwrap();
        for bad in ["europe/madrid", "Mars/Base", ""] {
            let err = svc.set(set(SettingKey::Timezone, bad)).unwrap_err();
            assert!(matches!(
                err,
                SettingsError::Config(ConfigError::Timezone(_))
            ));
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn unsupported_version_rejected() {
        let (_dir, svc) = service(None);
        let mut request = set(SettingKey::Timezone, "UTC");
        request.v = 2;
        assert!(matches!(svc.set(request), Err(SettingsError::Unsupported)));
    }

    #[test]
    fn rotate_returns_token_once_view_hides_it() {
        let (_dir, svc) = service(None);
        let done = svc.set(set(SettingKey::LocalAuth, "token")).unwrap();
        assert!(done.token.as_deref().is_some_and(|t| t.starts_with("hpl_")));
        assert!(done.view.auth);
        let json = serde_json::to_string(&svc.view().unwrap()).unwrap();
        assert!(!json.contains("hpl_"), "{json}");
        let json = serde_json::to_string(&done.view).unwrap();
        assert!(!json.contains("hpl_"), "{json}");
    }

    #[test]
    fn restart_needed_after_rotate_and_after_off() {
        let boot = generate_token().unwrap();
        let (_dir, svc) = service(Some(TokenDigest::of(&boot)));
        let rotated = svc.set(set(SettingKey::LocalAuth, "token")).unwrap();
        assert!(rotated.view.restart_needed);
        let off = svc.set(set(SettingKey::LocalAuth, "off")).unwrap();
        assert!(off.view.restart_needed);
        let (_dir, plain) = service(None);
        assert!(!plain.view().unwrap().restart_needed);
    }

    #[test]
    fn off_while_non_loopback_needs_token() {
        let (dir, svc) = service(None);
        let token = generate_token().unwrap();
        let path = dir.path().join("config.json");
        let text = format!(r#"{{"local":{{"addr":"0.0.0.0:7480","token":"{token}"}}}}"#);
        std::fs::write(&path, text).unwrap();
        let before = std::fs::read(&path).unwrap();
        let err = svc.set(set(SettingKey::LocalAuth, "off")).unwrap_err();
        assert!(matches!(
            err,
            SettingsError::Config(ConfigError::NeedsToken(_))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn broken_config_is_error_not_overwritten() {
        let (dir, svc) = service(None);
        let path = dir.path().join("config.json");
        std::fs::write(&path, "{not json").unwrap();
        assert!(matches!(
            svc.set(set(SettingKey::Timezone, "UTC")),
            Err(SettingsError::Config(ConfigError::Parse { .. }))
        ));
        assert!(matches!(svc.view(), Err(SettingsError::Config(_))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");
    }
}
