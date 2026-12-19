use serde::{Deserialize, Serialize};

use crate::domain::PersonaSection;

pub const LOSERS_V: u8 = 1;
pub const CONFIG_V: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LosersView {
    pub v: u8,
    pub sections: Vec<SectionLosers>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionLosers {
    pub section: PersonaSection,
    pub rev: String,
    pub current: Option<String>,
    pub losers: Vec<LoserVersion>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoserVersion {
    pub rev: String,
    pub at_ms: i64,
    pub device: String,
    pub client: String,
    pub content: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DismissRequest {
    pub v: u8,
    pub section: PersonaSection,
    pub rev: String,
    pub device: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DismissResponse {
    pub v: u8,
    pub remaining: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingKey {
    Timezone,
    LocalAuth,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigSet {
    pub v: u8,
    pub key: SettingKey,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigView {
    pub v: u8,
    pub timezone: Option<String>,
    pub auth: bool,
    pub addr: String,
    pub restart_needed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigSetResponse {
    pub v: u8,
    pub view: ConfigView,
    pub token: Option<String>,
}
