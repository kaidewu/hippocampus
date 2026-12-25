use serde::{Deserialize, Serialize};

use super::detail::EntityRef;
use crate::domain::{Author, DocKind};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelationParams {
    pub from: String,
    #[serde(rename = "type")]
    pub edge_type: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RelationDetail {
    pub from: EntityRef,
    pub to: EntityRef,
    pub edge_type: String,
    pub note: Option<String>,
    pub recorded_at: i64,
    pub source: RelationSource,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RelationSource {
    Recorded(SourceExcerpt),
    None,
    Forgotten,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SourceExcerpt {
    pub handle: String,
    pub kind: DocKind,
    pub lang: String,
    pub author: Author,
    pub client: String,
    pub occurred_at: Option<String>,
    pub saved_at: i64,
    pub excerpt: String,
    pub truncated: bool,
}
