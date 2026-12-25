use serde::Serialize;

use super::read::LinkDir;
use crate::domain::NodeType;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GraphNode {
    pub handle: String,
    pub name: String,
    pub node_type: NodeType,
    pub degree: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GraphLink {
    pub source: String,
    pub target: String,
    pub relations: Vec<GraphRelation>,
}

/// `dir` is seen from the link's `source`: `out` runs from source to target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GraphRelation {
    pub dir: LinkDir,
    pub edge_type: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct GraphResponse {
    pub nodes: Vec<GraphNode>,
    pub links: Vec<GraphLink>,
    pub total: u64,
}
