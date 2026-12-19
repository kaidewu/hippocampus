use serde::{Deserialize, Serialize};

pub const PROFILE_V: u8 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileView {
    pub v: u8,
    pub rev: String,
    pub content: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileWrite {
    pub v: u8,
    pub content: String,
    pub base_rev: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ProfileResponse {
    Written {
        rev: String,
    },
    Unchanged {
        rev: String,
    },
    Conflict {
        rev: String,
        content: Option<String>,
    },
}
