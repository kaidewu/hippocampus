use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::domain::NodeType;

pub const MERGE_V: u8 = 1;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MergeRequest {
    pub v: u8,
    pub a: String,
    pub b: String,
    #[serde(default)]
    pub confirm: Option<MergePair>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergePair {
    pub survivor: Uuid,
    pub loser: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum MergeResponse {
    Preview(MergePreview),
    Done(MergeDone),
    Already(MergeDone),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergePreview {
    pub v: u8,
    pub pair: MergePair,
    pub survivor: MergeNode,
    pub loser: MergeNode,
    pub aliases: u32,
    pub links: u32,
    pub documents: u32,
    pub attachments: u32,
    pub self_links: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeNode {
    pub handle: String,
    pub name: String,
    pub node_type: NodeType,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeDone {
    pub v: u8,
    pub survivor: String,
}
