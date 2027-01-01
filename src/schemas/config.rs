use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use crate::domain::AuthorityCert;

pub const DEFAULT_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 7473);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(default)]
    pub local: LocalConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud: Option<CloudLink>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudLink {
    pub url: String,
    pub token: String,
    pub token_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "pem_text")]
    pub authority: Option<AuthorityCert>,
}

/// Only an absent field is `None`, which means the public roots.
mod pem_text {
    use super::*;

    pub fn serialize<S: Serializer>(
        authority: &Option<AuthorityCert>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        authority
            .as_ref()
            .map(AuthorityCert::to_pem)
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<AuthorityCert>, D::Error> {
        let invalid = |reason: &dyn fmt::Display| {
            serde::de::Error::custom(format!("cloud.authority: {reason}"))
        };
        let pem = String::deserialize(deserializer).map_err(|_| invalid(&"not a text"))?;
        AuthorityCert::from_pem(pem.as_bytes())
            .map(Some)
            .map_err(|e| invalid(&e))
    }
}

impl fmt::Debug for CloudLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudLink")
            .field("url", &self.url)
            .field("token", &"<redacted>")
            .field("token_id", &self.token_id)
            .field("authority", &self.authority)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalConfig {
    #[serde(default = "default_addr")]
    pub addr: SocketAddr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

fn default_addr() -> SocketAddr {
    DEFAULT_ADDR
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self {
            addr: DEFAULT_ADDR,
            token: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_object_is_default() {
        let config: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.local.addr, "127.0.0.1:7473".parse().unwrap());
    }

    #[test]
    fn full_config_round_trips() {
        let config = Config {
            db: Some("/tmp/a/h.db".into()),
            model_dir: Some("/tmp/a/model".into()),
            timezone: Some("Europe/Madrid".into()),
            local: LocalConfig {
                addr: "0.0.0.0:7480".parse().unwrap(),
                token: Some("hpl_x".into()),
            },
            cloud: Some(CloudLink {
                url: "http://10.0.0.5:7474".into(),
                token: "hpd_x".into(),
                token_id: Uuid::nil(),
                authority: None,
            }),
        };
        let json = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&json).unwrap(), config);
    }

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(serde_json::from_str::<Config>(r#"{"cloud":{}}"#).is_err());
        assert!(serde_json::from_str::<Config>(r#"{"cloud2":{}}"#).is_err());
        let extra = r#"{"cloud":{"url":"u","token":"t","token_id":"00000000-0000-0000-0000-000000000000","x":1}}"#;
        assert!(serde_json::from_str::<Config>(extra).is_err());
        assert!(serde_json::from_str::<Config>(r#"{"local":{"port":1}}"#).is_err());
    }

    #[test]
    fn none_fields_are_not_serialized() {
        let json = serde_json::to_string(&Config::default()).unwrap();
        assert_eq!(json, r#"{"local":{"addr":"127.0.0.1:7473"}}"#);
    }
}
