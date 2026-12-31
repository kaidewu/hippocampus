use rmcp::schemars;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::domain::NodeType;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RememberInput {
    /// The user's words, verbatim, in any language.
    pub text: Option<String>,
    /// "reflection" (default) or "journal".
    pub kind: Option<String>,
    /// When it happened: YYYY, YYYY-MM or YYYY-MM-DD.
    pub occurred_at: Option<String>,
    /// ISO 639-1 code or "und"; detected when absent.
    pub lang: Option<String>,
    /// "agent" (default) or "user" (verbatim user words).
    pub author: Option<String>,
    /// People, places, themes and other entities mentioned in the text.
    #[serde(default)]
    pub entities: Vec<EntityInput>,
    /// Typed links between entities of this call or existing nodes.
    #[serde(default)]
    pub links: Vec<LinkInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EntityInput {
    /// Handle of an existing node, such as "n:7kq2m9".
    #[serde(rename = "ref")]
    pub reference: Option<String>,
    /// Node type: Self, Person, Place, Event, Theme, Emotion, Goal, OpenThread, Value, Term,
    /// Routine, Health, Item or Brand.
    #[serde(rename = "type")]
    pub node_type: String,
    /// Canonical Spanish name; required without `ref`.
    pub name: Option<String>,
    /// Other names, in any language.
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Spanish summary that replaces the stored one; condense, never append.
    pub summary: Option<String>,
    /// "open" or "closed", only on an existing OpenThread, with `text` and `author: "user"`:
    /// "closed" when the user says it is resolved, "open" when they reopen it or say it is still
    /// open. Only the user's own statement closes a thread, never your judgment.
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkInput {
    /// Entity name, alias or node handle.
    pub from: String,
    /// Lowercase slug such as "friend_of".
    #[serde(rename = "type")]
    pub edge_type: String,
    /// Entity name, alias or node handle.
    pub to: String,
    /// Short Spanish note about the link.
    pub note: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DocStatus {
    New,
    Duplicate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeStatus {
    New,
    Updated,
    Unchanged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DocOutcome {
    pub handle: String,
    pub status: DocStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NodeOutcome {
    pub handle: String,
    pub name: String,
    pub node_type: NodeType,
    pub status: NodeStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PossibleDuplicate {
    pub handle: String,
    pub existing: String,
    pub name: String,
    pub node_type: NodeType,
    pub similarity: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RememberOutcome {
    pub document: Option<DocOutcome>,
    pub nodes: Vec<NodeOutcome>,
    pub links_new: u32,
    pub links_updated: u32,
    pub links_unchanged: u32,
    pub possible_duplicates: Vec<PossibleDuplicate>,
}
