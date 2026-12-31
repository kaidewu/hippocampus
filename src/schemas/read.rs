use rmcp::schemars;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::persona::PersonaPage;
use crate::domain::{Author, DocKind, LangTag, NodeType};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadInput {
    /// Node handle such as "n:7kq2m9", document handle such as "d:x4b8tq", or persona section such as "p:identity".
    pub handle: String,
    /// Character offset to continue a long node card or document, as given by the previous page; ignored for persona sections.
    pub offset: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkDir {
    Out,
    In,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardEdge {
    pub dir: LinkDir,
    pub edge_type: String,
    pub other_handle: String,
    pub other_name: String,
    pub other_type: NodeType,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardDoc {
    pub handle: String,
    pub date: String,
    pub kind: DocKind,
    pub first_line: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeCard {
    pub handle: String,
    pub name: String,
    pub node_type: NodeType,
    pub aliases: Vec<String>,
    pub summary: Option<String>,
    /// UTC date, only for a closed thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_on: Option<String>,
    pub edges: Vec<CardEdge>,
    pub docs: Vec<CardDoc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageNode {
    pub handle: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentPage {
    pub handle: String,
    pub date: String,
    pub kind: DocKind,
    pub lang: LangTag,
    pub author: Author,
    pub client: String,
    pub nodes: Vec<PageNode>,
    pub start: u32,
    pub end: u32,
    pub total: u32,
    pub next_offset: Option<u32>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReadOutput {
    Node(NodeCard),
    Document(DocumentPage),
    Persona(PersonaPage),
}
