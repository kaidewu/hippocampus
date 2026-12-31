use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::hlc::Hlc;
use super::types::{
    AttachmentOwner, Author, DocKind, EdgeType, LangTag, NodeType, OriginalEntity, OriginalField,
    PersonaSection, ThreadStatus,
};

pub const PAYLOAD_V: u8 = 1;
pub const REDACT_V: u8 = 2;
pub const RENAME_V: u8 = 2;
pub const STATUS_V: u8 = 3;
pub const SCRUBBED_PAYLOAD: &str = "null";

#[derive(Debug, thiserror::Error)]
pub enum ChangeError {
    #[error("unsupported change {entity}/{op} v{v}")]
    Unsupported { entity: String, op: String, v: u8 },
    #[error("malformed {0} payload")]
    Malformed(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampField {
    Name,
    Summary,
    Note,
    Content,
    Row,
    Create,
    Status,
    Original(OriginalField),
}

impl StampField {
    pub fn as_str(&self) -> &'static str {
        match self {
            StampField::Name => "name",
            StampField::Summary => "summary",
            StampField::Note => "note",
            StampField::Content => "content",
            StampField::Row => "row",
            StampField::Create => "create",
            StampField::Status => "status",
            StampField::Original(OriginalField::Name) => "original:name",
            StampField::Original(OriginalField::Summary) => "original:summary",
            StampField::Original(OriginalField::Note) => "original:note",
            StampField::Original(OriginalField::NoteMerged) => "original:note_merged",
            StampField::Original(OriginalField::Text) => "original:text",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampRule {
    Later,
    Earlier,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeRecord {
    pub change_id: Uuid,
    pub device_id: String,
    pub hlc: Hlc,
    pub change: Change,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeCreate {
    pub v: u8,
    #[serde(rename = "type")]
    pub node_type: NodeType,
    pub name: String,
    pub summary: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeFields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ThreadStatus>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeSet {
    pub v: u8,
    pub set: NodeFields,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeAddAlias {
    pub v: u8,
    pub alias: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentCreate {
    pub v: u8,
    pub kind: DocKind,
    pub author: Author,
    pub client: String,
    pub lang: LangTag,
    pub text: String,
    pub text_hash: String,
    pub occurred_at: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeMerge {
    pub v: u8,
    pub survivor_id: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeDocumentAdd {
    pub v: u8,
    pub document_id: Uuid,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeCreate {
    pub v: u8,
    pub src_id: Uuid,
    pub dst_id: Uuid,
    #[serde(rename = "type")]
    pub edge_type: EdgeType,
    pub note: Option<String>,
    pub source_doc_id: Option<Uuid>,
    pub created_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeFields {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeSet {
    pub v: u8,
    pub set: EdgeFields,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonaSet {
    pub v: u8,
    pub section: PersonaSection,
    pub content: String,
    pub client: String,
    pub base_rev: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginalSet {
    pub v: u8,
    pub entity: OriginalEntity,
    pub field: OriginalField,
    pub lang: LangTag,
    pub text: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerSet {
    pub v: u8,
    pub name: String,
    pub source_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobCreate {
    pub v: u8,
    pub sha256: String,
    pub mime: String,
    pub size: i64,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentAdd {
    pub v: u8,
    pub owner: AttachmentOwner,
    pub blob_sha256: String,
    pub caption: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationSet {
    pub v: u8,
    pub client: String,
    pub external_id: String,
    pub title: String,
    pub text: String,
    pub project: Option<String>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub msg_count: Option<i64>,
    pub raw_sha256: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RedactTarget {
    Node,
    Document,
    Conversation,
}

impl RedactTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Document => "document",
            Self::Conversation => "conversation",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Redact {
    pub v: u8,
    pub target: RedactTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scrubbed {
    pub entity: &'static str,
    pub op: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    NodeCreate(Uuid, NodeCreate),
    NodeUpdate(Uuid, NodeSet),
    NodeAddAlias(Uuid, NodeAddAlias),
    NodeMerge(Uuid, NodeMerge),
    DocumentCreate(Uuid, DocumentCreate),
    NodeDocumentAdd(Uuid, NodeDocumentAdd),
    EdgeCreate(Uuid, EdgeCreate),
    EdgeUpdate(Uuid, EdgeSet),
    PersonaSet(Uuid, PersonaSet),
    OriginalSet(Uuid, OriginalSet),
    MarkerSet(Uuid, MarkerSet),
    BlobCreate(Uuid, BlobCreate),
    AttachmentAdd(Uuid, AttachmentAdd),
    ConversationSet(Uuid, ConversationSet),
    Redact(Uuid, Redact),
    Scrubbed(Uuid, Scrubbed),
}

impl Change {
    pub fn entity(&self) -> &'static str {
        match self {
            Change::NodeCreate(..)
            | Change::NodeUpdate(..)
            | Change::NodeAddAlias(..)
            | Change::NodeMerge(..) => "node",
            Change::DocumentCreate(..) => "document",
            Change::NodeDocumentAdd(..) => "node_document",
            Change::EdgeCreate(..) | Change::EdgeUpdate(..) => "edge",
            Change::PersonaSet(..) => "persona",
            Change::OriginalSet(..) => "original",
            Change::MarkerSet(..) => "marker",
            Change::BlobCreate(..) => "blob",
            Change::AttachmentAdd(..) => "attachment",
            Change::ConversationSet(..) => "conversation",
            Change::Redact(_, r) => r.target.as_str(),
            Change::Scrubbed(_, s) => s.entity,
        }
    }

    pub fn op(&self) -> &'static str {
        match self {
            Change::NodeCreate(..)
            | Change::DocumentCreate(..)
            | Change::EdgeCreate(..)
            | Change::BlobCreate(..) => "create",
            Change::NodeUpdate(..) | Change::EdgeUpdate(..) => "update",
            Change::NodeAddAlias(..) => "add_alias",
            Change::NodeMerge(..) => "merge",
            Change::NodeDocumentAdd(..) | Change::AttachmentAdd(..) => "add",
            Change::PersonaSet(..)
            | Change::OriginalSet(..)
            | Change::MarkerSet(..)
            | Change::ConversationSet(..) => "set",
            Change::Redact(..) => "redact",
            Change::Scrubbed(_, s) => s.op,
        }
    }

    pub fn entity_id(&self) -> Uuid {
        match self {
            Change::NodeCreate(id, _)
            | Change::NodeUpdate(id, _)
            | Change::NodeAddAlias(id, _)
            | Change::NodeMerge(id, _)
            | Change::DocumentCreate(id, _)
            | Change::NodeDocumentAdd(id, _)
            | Change::EdgeCreate(id, _)
            | Change::EdgeUpdate(id, _)
            | Change::PersonaSet(id, _)
            | Change::OriginalSet(id, _)
            | Change::MarkerSet(id, _)
            | Change::BlobCreate(id, _)
            | Change::AttachmentAdd(id, _)
            | Change::ConversationSet(id, _)
            | Change::Redact(id, _)
            | Change::Scrubbed(id, _) => *id,
        }
    }

    pub fn payload_json(&self) -> serde_json::Result<String> {
        match self {
            Change::NodeCreate(_, p) => serde_json::to_string(p),
            Change::NodeUpdate(_, p) => serde_json::to_string(p),
            Change::NodeAddAlias(_, p) => serde_json::to_string(p),
            Change::NodeMerge(_, p) => serde_json::to_string(p),
            Change::DocumentCreate(_, p) => serde_json::to_string(p),
            Change::NodeDocumentAdd(_, p) => serde_json::to_string(p),
            Change::EdgeCreate(_, p) => serde_json::to_string(p),
            Change::EdgeUpdate(_, p) => serde_json::to_string(p),
            Change::PersonaSet(_, p) => serde_json::to_string(p),
            Change::OriginalSet(_, p) => serde_json::to_string(p),
            Change::MarkerSet(_, p) => serde_json::to_string(p),
            Change::BlobCreate(_, p) => serde_json::to_string(p),
            Change::AttachmentAdd(_, p) => serde_json::to_string(p),
            Change::ConversationSet(_, p) => serde_json::to_string(p),
            Change::Redact(_, p) => serde_json::to_string(p),
            Change::Scrubbed(..) => Ok(SCRUBBED_PAYLOAD.to_owned()),
        }
    }

    pub fn from_parts(
        entity: &str,
        op: &str,
        id: Uuid,
        payload: &str,
    ) -> Result<Change, ChangeError> {
        let unsupported = |v| ChangeError::Unsupported {
            entity: entity.to_owned(),
            op: op.to_owned(),
            v,
        };
        let version = || {
            serde_json::from_str::<Versioned>(payload)
                .map(|p| p.v)
                .unwrap_or(0)
        };
        let Some(&(entity, op)) = KNOWN.iter().find(|k| **k == (entity, op)) else {
            return Err(unsupported(version()));
        };
        if payload == SCRUBBED_PAYLOAD {
            return Ok(Change::Scrubbed(id, Scrubbed { entity, op }));
        }
        let v = serde_json::from_str::<Versioned>(payload)
            .map_err(|_| ChangeError::Malformed(entity))?
            .v;
        let supported = if op == "redact" {
            v == PAYLOAD_V || v == REDACT_V
        } else {
            v == PAYLOAD_V
                || (entity == "node" && op == "update" && (v == RENAME_V || v == STATUS_V))
        };
        if !supported {
            return Err(unsupported(v));
        }
        Ok(match (entity, op) {
            ("node", "create") => Change::NodeCreate(id, parse(payload, entity)?),
            ("node", "update") => Change::NodeUpdate(id, parse_node_set(payload, entity)?),
            ("node", "add_alias") => Change::NodeAddAlias(id, parse(payload, entity)?),
            ("node", "merge") => Change::NodeMerge(id, parse(payload, entity)?),
            ("document", "create") => Change::DocumentCreate(id, parse(payload, entity)?),
            ("node_document", "add") => Change::NodeDocumentAdd(id, parse(payload, entity)?),
            ("edge", "create") => Change::EdgeCreate(id, parse(payload, entity)?),
            ("edge", "update") => Change::EdgeUpdate(id, parse(payload, entity)?),
            ("persona", "set") => Change::PersonaSet(id, parse(payload, entity)?),
            ("original", "set") => Change::OriginalSet(id, parse(payload, entity)?),
            ("marker", "set") => Change::MarkerSet(id, parse(payload, entity)?),
            ("blob", "create") => Change::BlobCreate(id, parse(payload, entity)?),
            ("attachment", "add") => Change::AttachmentAdd(id, parse(payload, entity)?),
            ("conversation", "set") => Change::ConversationSet(id, parse(payload, entity)?),
            _ => {
                let redact: Redact = parse(payload, op)?;
                let expected = match entity {
                    "node" => RedactTarget::Node,
                    "conversation" => RedactTarget::Conversation,
                    _ => RedactTarget::Document,
                };
                if redact.target != expected {
                    return Err(ChangeError::Malformed(op));
                }
                Change::Redact(id, redact)
            }
        })
    }

    pub fn stamp_slots(&self) -> Vec<(StampField, StampRule)> {
        let later = |present: bool, field| present.then_some((field, StampRule::Later));
        let create = Some((StampField::Create, StampRule::Earlier));
        match self {
            Change::NodeCreate(_, p) => later(p.summary.is_some(), StampField::Summary)
                .into_iter()
                .collect(),
            Change::NodeUpdate(_, p) => later(p.set.name.is_some(), StampField::Name)
                .into_iter()
                .chain(later(p.set.summary.is_some(), StampField::Summary))
                .chain(later(p.set.status.is_some(), StampField::Status))
                .collect(),
            Change::DocumentCreate(..) | Change::BlobCreate(..) => create.into_iter().collect(),
            Change::EdgeCreate(_, p) => create
                .into_iter()
                .chain(later(p.note.is_some(), StampField::Note))
                .collect(),
            Change::EdgeUpdate(_, p) => later(p.set.note.is_some(), StampField::Note)
                .into_iter()
                .collect(),
            Change::PersonaSet(..) => vec![(StampField::Content, StampRule::Later)],
            Change::OriginalSet(_, p) => {
                vec![(StampField::Original(p.field), StampRule::Later)]
            }
            Change::ConversationSet(..) => vec![(StampField::Row, StampRule::Later)],
            _ => Vec::new(),
        }
    }
}

#[derive(Deserialize)]
struct Versioned {
    v: u8,
}

const KNOWN: [(&str, &str); 17] = [
    ("node", "create"),
    ("node", "update"),
    ("node", "add_alias"),
    ("node", "merge"),
    ("document", "create"),
    ("node_document", "add"),
    ("edge", "create"),
    ("edge", "update"),
    ("persona", "set"),
    ("original", "set"),
    ("marker", "set"),
    ("blob", "create"),
    ("attachment", "add"),
    ("conversation", "set"),
    ("node", "redact"),
    ("document", "redact"),
    ("conversation", "redact"),
];

pub fn known_entity(entity: &str) -> bool {
    KNOWN.iter().any(|(e, _)| *e == entity)
}

pub fn known_op(op: &str) -> bool {
    KNOWN.iter().any(|(_, o)| *o == op)
}

fn parse<T: serde::de::DeserializeOwned>(
    payload: &str,
    what: &'static str,
) -> Result<T, ChangeError> {
    serde_json::from_str(payload).map_err(|_| ChangeError::Malformed(what))
}

// A status travels alone, so a v3 record never renames or resummarizes a node.
fn parse_node_set(payload: &str, what: &'static str) -> Result<NodeSet, ChangeError> {
    let p: NodeSet = parse(payload, what)?;
    let status_only = p.set.status.is_some() && p.set.name.is_none() && p.set.summary.is_none();
    let valid = if p.v == STATUS_V {
        status_only
    } else {
        p.set.status.is_none()
    };
    valid.then_some(p).ok_or(ChangeError::Malformed(what))
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Uuid = Uuid::from_u128(0xa);
    const B: Uuid = Uuid::from_u128(0xb);
    const A_STR: &str = "00000000-0000-0000-0000-00000000000a";
    const B_STR: &str = "00000000-0000-0000-0000-00000000000b";

    fn case(change: Change, entity: &str, op: &str, id: Uuid, json: String) {
        assert_eq!(change.entity(), entity);
        assert_eq!(change.op(), op);
        assert_eq!(change.entity_id(), id);
        assert_eq!(change.payload_json().unwrap(), json);
    }

    #[test]
    fn node_create_and_update() {
        let create = NodeCreate {
            v: PAYLOAD_V,
            node_type: NodeType::Person,
            name: "Ana Ruiz".into(),
            summary: None,
            created_at: 1765123456789,
        };
        case(
            Change::NodeCreate(A, create),
            "node",
            "create",
            A,
            r#"{"v":1,"type":"Person","name":"Ana Ruiz","summary":null,"created_at":1765123456789}"#.into(),
        );
        let set = NodeSet {
            v: PAYLOAD_V,
            set: NodeFields {
                name: None,
                summary: Some("Friend".into()),
                status: None,
            },
        };
        case(
            Change::NodeUpdate(A, set),
            "node",
            "update",
            A,
            r#"{"v":1,"set":{"summary":"Friend"}}"#.into(),
        );
    }

    #[test]
    fn node_alias_and_document_link() {
        let alias = NodeAddAlias {
            v: PAYLOAD_V,
            alias: "Ani".into(),
        };
        case(
            Change::NodeAddAlias(A, alias),
            "node",
            "add_alias",
            A,
            r#"{"v":1,"alias":"Ani"}"#.into(),
        );
        let link = NodeDocumentAdd {
            v: PAYLOAD_V,
            document_id: B,
        };
        case(
            Change::NodeDocumentAdd(A, link),
            "node_document",
            "add",
            A,
            format!(r#"{{"v":1,"document_id":"{B_STR}"}}"#),
        );
    }

    #[test]
    fn document_create() {
        let doc = DocumentCreate {
            v: PAYLOAD_V,
            kind: DocKind::Reflection,
            author: Author::Agent,
            client: "claude-code".into(),
            lang: LangTag::new("en").unwrap(),
            text: "Went for a walk".into(),
            text_hash: "ab".repeat(32),
            occurred_at: Some("2026-09".into()),
            created_at: 1,
        };
        let json = format!(
            r#"{{"v":1,"kind":"reflection","author":"agent","client":"claude-code","lang":"en","text":"Went for a walk","text_hash":"{}","occurred_at":"2026-09","created_at":1}}"#,
            "ab".repeat(32)
        );
        case(
            Change::DocumentCreate(B, doc),
            "document",
            "create",
            B,
            json,
        );
    }

    #[test]
    fn edge_create_and_update() {
        let edge = EdgeCreate {
            v: PAYLOAD_V,
            src_id: A,
            dst_id: B,
            edge_type: EdgeType::new("friend_of").unwrap(),
            note: None,
            source_doc_id: Some(B),
            created_at: 2,
        };
        let json = format!(
            r#"{{"v":1,"src_id":"{A_STR}","dst_id":"{B_STR}","type":"friend_of","note":null,"source_doc_id":"{B_STR}","created_at":2}}"#
        );
        case(Change::EdgeCreate(A, edge), "edge", "create", A, json);
        let set = EdgeSet {
            v: PAYLOAD_V,
            set: EdgeFields {
                note: Some("met at work".into()),
            },
        };
        case(
            Change::EdgeUpdate(A, set),
            "edge",
            "update",
            A,
            r#"{"v":1,"set":{"note":"met at work"}}"#.into(),
        );
    }

    #[test]
    fn persona_set() {
        let set = PersonaSet {
            v: PAYLOAD_V,
            section: PersonaSection::Identity,
            content: "Calm and curious.".into(),
            client: "claude-code".into(),
            base_rev: "0000000000000.00000".into(),
        };
        case(
            Change::PersonaSet(A, set),
            "persona",
            "set",
            A,
            r#"{"v":1,"section":"identity","content":"Calm and curious.","client":"claude-code","base_rev":"0000000000000.00000"}"#.into(),
        );
    }

    #[test]
    fn original_set() {
        let original = OriginalSet {
            v: PAYLOAD_V,
            entity: OriginalEntity::Document,
            field: OriginalField::Text,
            lang: LangTag::new("en").unwrap(),
            text: "Went for a walk".into(),
            created_at: 1,
        };
        case(
            Change::OriginalSet(A, original),
            "original",
            "set",
            A,
            r#"{"v":1,"entity":"document","field":"text","lang":"en","text":"Went for a walk","created_at":1}"#.into(),
        );
    }

    #[test]
    fn marker_set() {
        let marker = MarkerSet {
            v: PAYLOAD_V,
            name: "migration:agent-k".into(),
            source_sha256: "cd".repeat(32),
        };
        let json = format!(
            r#"{{"v":1,"name":"migration:agent-k","source_sha256":"{}"}}"#,
            "cd".repeat(32)
        );
        case(Change::MarkerSet(B, marker), "marker", "set", B, json);
    }

    #[test]
    fn blob_create() {
        let blob = BlobCreate {
            v: PAYLOAD_V,
            sha256: "ab".repeat(32),
            mime: "image/png".into(),
            size: 12,
            created_at: 1,
        };
        let json = format!(
            r#"{{"v":1,"sha256":"{}","mime":"image/png","size":12,"created_at":1}}"#,
            "ab".repeat(32)
        );
        case(Change::BlobCreate(A, blob), "blob", "create", A, json);
    }

    #[test]
    fn attachment_add() {
        let attachment = AttachmentAdd {
            v: PAYLOAD_V,
            owner: AttachmentOwner::Node,
            blob_sha256: "ab".repeat(32),
            caption: Some("On the hook".into()),
            created_at: 1,
        };
        let json = format!(
            r#"{{"v":1,"owner":"node","blob_sha256":"{}","caption":"On the hook","created_at":1}}"#,
            "ab".repeat(32)
        );
        case(
            Change::AttachmentAdd(A, attachment),
            "attachment",
            "add",
            A,
            json,
        );
    }

    #[test]
    fn conversation_set() {
        let conversation = ConversationSet {
            v: PAYLOAD_V,
            client: "claude-code".into(),
            external_id: "s-1".into(),
            title: "Glaze notes".into(),
            text: "# Glaze notes".into(),
            project: None,
            started_at: None,
            ended_at: None,
            msg_count: None,
            raw_sha256: None,
            created_at: 1,
        };
        case(
            Change::ConversationSet(B, conversation),
            "conversation",
            "set",
            B,
            r##"{"v":1,"client":"claude-code","external_id":"s-1","title":"Glaze notes","text":"# Glaze notes","project":null,"started_at":null,"ended_at":null,"msg_count":null,"raw_sha256":null,"created_at":1}"##.into(),
        );
    }

    #[test]
    fn payload_round_trips() {
        let set = NodeSet {
            v: PAYLOAD_V,
            set: NodeFields {
                name: None,
                summary: Some("x".into()),
                status: None,
            },
        };
        let json = Change::NodeUpdate(A, set.clone()).payload_json().unwrap();
        assert_eq!(serde_json::from_str::<NodeSet>(&json).unwrap(), set);
    }

    fn sample_changes() -> Vec<Change> {
        let lang = || LangTag::new("en").unwrap();
        vec![
            Change::NodeCreate(
                A,
                NodeCreate {
                    v: PAYLOAD_V,
                    node_type: NodeType::Person,
                    name: "Ana Ruiz".into(),
                    summary: Some("Friend".into()),
                    created_at: 1,
                },
            ),
            Change::NodeUpdate(
                A,
                NodeSet {
                    v: PAYLOAD_V,
                    set: NodeFields {
                        name: None,
                        summary: Some("x".into()),
                        status: None,
                    },
                },
            ),
            Change::NodeAddAlias(
                A,
                NodeAddAlias {
                    v: PAYLOAD_V,
                    alias: "Ani".into(),
                },
            ),
            Change::DocumentCreate(
                B,
                DocumentCreate {
                    v: PAYLOAD_V,
                    kind: DocKind::Reflection,
                    author: Author::Agent,
                    client: "c".into(),
                    lang: lang(),
                    text: "t".into(),
                    text_hash: "ab".repeat(32),
                    occurred_at: None,
                    created_at: 1,
                },
            ),
            Change::NodeDocumentAdd(
                A,
                NodeDocumentAdd {
                    v: PAYLOAD_V,
                    document_id: B,
                },
            ),
            Change::EdgeCreate(
                A,
                EdgeCreate {
                    v: PAYLOAD_V,
                    src_id: A,
                    dst_id: B,
                    edge_type: EdgeType::new("friend_of").unwrap(),
                    note: Some("n".into()),
                    source_doc_id: None,
                    created_at: 2,
                },
            ),
            Change::EdgeUpdate(
                A,
                EdgeSet {
                    v: PAYLOAD_V,
                    set: EdgeFields {
                        note: Some("m".into()),
                    },
                },
            ),
            Change::PersonaSet(
                A,
                PersonaSet {
                    v: PAYLOAD_V,
                    section: PersonaSection::Identity,
                    content: "c".into(),
                    client: "c".into(),
                    base_rev: "0000000000000.00000".into(),
                },
            ),
            Change::OriginalSet(
                A,
                OriginalSet {
                    v: PAYLOAD_V,
                    entity: OriginalEntity::Document,
                    field: OriginalField::Text,
                    lang: lang(),
                    text: "t".into(),
                    created_at: 1,
                },
            ),
            Change::MarkerSet(
                B,
                MarkerSet {
                    v: PAYLOAD_V,
                    name: "m".into(),
                    source_sha256: "cd".repeat(32),
                },
            ),
            Change::BlobCreate(
                A,
                BlobCreate {
                    v: PAYLOAD_V,
                    sha256: "ab".repeat(32),
                    mime: "image/png".into(),
                    size: 1,
                    created_at: 1,
                },
            ),
            Change::AttachmentAdd(
                A,
                AttachmentAdd {
                    v: PAYLOAD_V,
                    owner: AttachmentOwner::Node,
                    blob_sha256: "ab".repeat(32),
                    caption: None,
                    created_at: 1,
                },
            ),
            Change::ConversationSet(
                B,
                ConversationSet {
                    v: PAYLOAD_V,
                    client: "c".into(),
                    external_id: "s".into(),
                    title: "t".into(),
                    text: "x".into(),
                    project: None,
                    started_at: None,
                    ended_at: None,
                    msg_count: None,
                    raw_sha256: None,
                    created_at: 1,
                },
            ),
            Change::Redact(
                A,
                Redact {
                    v: REDACT_V,
                    target: RedactTarget::Node,
                },
            ),
            Change::Redact(
                B,
                Redact {
                    v: REDACT_V,
                    target: RedactTarget::Document,
                },
            ),
            Change::Redact(
                A,
                Redact {
                    v: REDACT_V,
                    target: RedactTarget::Conversation,
                },
            ),
            Change::NodeMerge(
                A,
                NodeMerge {
                    v: PAYLOAD_V,
                    survivor_id: B,
                },
            ),
        ]
    }

    #[test]
    fn from_parts_round_trips_every_variant() {
        for change in sample_changes() {
            let json = change.payload_json().unwrap();
            let back = Change::from_parts(change.entity(), change.op(), change.entity_id(), &json);
            assert_eq!(back.unwrap(), change);
        }
    }

    #[test]
    fn null_decodes_to_scrubbed_for_every_known_pair() {
        for (entity, op) in KNOWN {
            let got = Change::from_parts(entity, op, A, "null").unwrap();
            assert_eq!(got, Change::Scrubbed(A, Scrubbed { entity, op }));
            assert_eq!((got.entity(), got.op()), (entity, op));
            assert_eq!(got.payload_json().unwrap(), SCRUBBED_PAYLOAD);
        }
    }

    #[test]
    fn unknown_pair_and_future_version_are_unsupported() {
        let unknown = Change::from_parts("node", "rename", A, r#"{"v":1}"#);
        assert!(matches!(
            unknown,
            Err(ChangeError::Unsupported { v: 1, .. })
        ));
        let future = Change::from_parts("node", "add_alias", A, r#"{"v":2,"alias":"x"}"#);
        assert!(matches!(future, Err(ChangeError::Unsupported { v: 2, .. })));
        let zero = Change::from_parts("node", "add_alias", A, r#"{"v":0,"alias":"x"}"#);
        assert!(matches!(zero, Err(ChangeError::Unsupported { v: 0, .. })));
    }

    #[test]
    fn redact_v1_and_v2_accepted() {
        for v in [1, 2] {
            let payload = format!(r#"{{"v":{v},"target":"node"}}"#);
            assert!(Change::from_parts("node", "redact", A, &payload).is_ok());
        }
        let v3 = Change::from_parts("node", "redact", A, r#"{"v":3,"target":"node"}"#);
        assert!(matches!(v3, Err(ChangeError::Unsupported { v: 3, .. })));
    }

    #[test]
    fn other_ops_v2_unsupported() {
        for (entity, op) in KNOWN
            .iter()
            .filter(|k| k.1 != "redact" && **k != ("node", "update"))
        {
            let got = Change::from_parts(entity, op, A, r#"{"v":2}"#);
            assert!(matches!(got, Err(ChangeError::Unsupported { v: 2, .. })));
        }
    }

    #[test]
    fn rename_is_v2_update() {
        let got = Change::from_parts("node", "update", A, r#"{"v":2,"set":{"name":"Alerce"}}"#);
        assert!(
            matches!(got, Ok(Change::NodeUpdate(_, p)) if p.set.name.as_deref() == Some("Alerce"))
        );
        let v4 = Change::from_parts("node", "update", A, r#"{"v":4,"set":{}}"#);
        assert!(matches!(v4, Err(ChangeError::Unsupported { v: 4, .. })));
    }

    #[test]
    fn status_is_a_v3_update_on_its_own() {
        let change = Change::NodeUpdate(
            A,
            NodeSet {
                v: STATUS_V,
                set: NodeFields {
                    status: Some(ThreadStatus::Closed),
                    ..NodeFields::default()
                },
            },
        );
        let json = r#"{"v":3,"set":{"status":"closed"}}"#;
        assert_eq!(change.payload_json().unwrap(), json);
        assert_eq!(
            Change::from_parts("node", "update", A, json).unwrap(),
            change
        );
        assert_eq!(
            change.stamp_slots(),
            [(StampField::Status, StampRule::Later)]
        );
        for bad in [
            r#"{"v":1,"set":{"status":"closed"}}"#,
            r#"{"v":2,"set":{"status":"closed"}}"#,
            r#"{"v":3,"set":{}}"#,
            r#"{"v":3,"set":{"status":"done"}}"#,
            r#"{"v":3,"set":{"status":"closed","summary":"x"}}"#,
            r#"{"v":3,"set":{"status":"closed","name":"x"}}"#,
        ] {
            let got = Change::from_parts("node", "update", A, bad);
            assert!(matches!(got, Err(ChangeError::Malformed("node"))), "{bad}");
        }
    }

    #[test]
    fn redact_target_must_match_entity() {
        let payload = r#"{"v":1,"target":"document"}"#;
        let got = Change::from_parts("node", "redact", A, payload);
        assert!(matches!(got, Err(ChangeError::Malformed(_))));
        assert!(Change::from_parts("document", "redact", A, payload).is_ok());
    }

    #[test]
    fn redact_target_mismatch_is_malformed() {
        let payload = r#"{"v":1,"target":"node"}"#;
        let got = Change::from_parts("conversation", "redact", A, payload);
        assert!(matches!(got, Err(ChangeError::Malformed(_))));
    }

    #[test]
    fn conversation_redact_round_trips() {
        let payload = r#"{"v":1,"target":"conversation"}"#;
        let c = Change::from_parts("conversation", "redact", A, payload).unwrap();
        assert_eq!((c.entity(), c.op()), ("conversation", "redact"));
    }

    #[test]
    fn malformed_message_never_quotes_the_payload() {
        let canary = "canary-private-text";
        for payload in [
            format!(r#"{{"v":1,"alias":7,"x":"{canary}"}}"#),
            format!("{{{canary}"),
        ] {
            let err = Change::from_parts("node", "add_alias", A, &payload).unwrap_err();
            assert!(matches!(err, ChangeError::Malformed(_)));
            assert!(!err.to_string().contains(canary));
        }
        let err = Change::from_parts("node", "rename", A, canary).unwrap_err();
        assert!(!err.to_string().contains(canary));
    }

    #[test]
    fn stamp_slots_follow_the_rule_table() {
        let slots: Vec<_> = sample_changes().iter().map(Change::stamp_slots).collect();
        use StampField::*;
        use StampRule::*;
        assert_eq!(slots[0], [(Summary, Later)]);
        assert_eq!(slots[1], [(Summary, Later)]);
        assert_eq!(slots[2], []);
        assert_eq!(slots[3], [(Create, Earlier)]);
        assert_eq!(slots[4], []);
        assert_eq!(slots[5], [(Create, Earlier), (Note, Later)]);
        assert_eq!(slots[6], [(Note, Later)]);
        assert_eq!(slots[7], [(Content, Later)]);
        assert_eq!(slots[8], [(Original(OriginalField::Text), Later)]);
        assert_eq!(slots[9], []);
        assert_eq!(slots[10], [(Create, Earlier)]);
        assert_eq!(slots[11], []);
        assert_eq!(slots[12], [(Row, Later)]);
        assert_eq!(slots[13], []);
        assert_eq!(
            Original(OriginalField::NoteMerged).as_str(),
            "original:note_merged"
        );
    }

    #[test]
    fn unset_optionals_claim_no_slot() {
        let bare = NodeCreate {
            v: PAYLOAD_V,
            node_type: NodeType::Person,
            name: "x".into(),
            summary: None,
            created_at: 1,
        };
        assert!(Change::NodeCreate(A, bare).stamp_slots().is_empty());
        let edge = EdgeCreate {
            v: PAYLOAD_V,
            src_id: A,
            dst_id: B,
            edge_type: EdgeType::new("friend_of").unwrap(),
            note: None,
            source_doc_id: None,
            created_at: 2,
        };
        let slots = Change::EdgeCreate(A, edge).stamp_slots();
        assert_eq!(slots, [(StampField::Create, StampRule::Earlier)]);
    }
}
