use serde::{Deserialize, Serialize};

use super::FieldError;
use super::read::{CardEdge, LinkDir};
use crate::domain::{Author, DocKind, ErrorCode, Hlc, NodeType, OriginalField};
use crate::storage::HistoryKey;

const MAX_CURSOR: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EntityRef {
    pub handle: String,
    pub name: String,
    pub node_type: NodeType,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DocumentRef {
    pub handle: String,
    pub date: String,
    pub kind: DocKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NodeDetail {
    pub handle: String,
    pub name: String,
    pub node_type: NodeType,
    pub summary: Option<String>,
    /// UTC day, only for a closed thread.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed_on: Option<String>,
    pub aliases: Vec<String>,
    pub links: Vec<CardEdge>,
    pub redirected_from: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HistoryEvent {
    Created {
        name: String,
        node_type: NodeType,
        summary: Option<String>,
        created_at: i64,
    },
    SummarySet {
        summary: String,
    },
    AliasAdded {
        alias: String,
    },
    Merged,
    Closed,
    Reopened,
    DocumentLinked {
        document: Option<DocumentRef>,
    },
    LinkCreated {
        dir: LinkDir,
        edge_type: String,
        other: Option<EntityRef>,
        note: Option<String>,
    },
    LinkNoteSet {
        note: String,
    },
    OriginalSet {
        field: OriginalField,
        lang: String,
    },
    AttachmentAdded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    pub at: i64,
    pub device: String,
    pub merged: bool,
    #[serde(flatten)]
    pub event: HistoryEvent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HistoryPage {
    pub items: Vec<HistoryEntry>,
    pub next: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryParams {
    pub before: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DocOriginal {
    pub lang: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DocumentDetail {
    pub handle: String,
    pub date: String,
    pub kind: DocKind,
    pub lang: String,
    pub author: Author,
    pub client: String,
    pub text: String,
    pub nodes: Vec<EntityRef>,
    pub original: Option<DocOriginal>,
    pub occurred_at: Option<String>,
    pub saved_at: i64,
}

pub fn history_cursor(key: &HistoryKey) -> String {
    format!("{}.{}", key.hlc.encode(), key.seq)
}

pub fn parse_history_cursor(raw: &str) -> Result<HistoryKey, FieldError> {
    let bad = || FieldError {
        path: "before".to_owned(),
        code: ErrorCode::InvalidValue,
        message: "invalid cursor".to_owned(),
    };
    if raw.chars().count() > MAX_CURSOR {
        return Err(bad());
    }
    let (hlc, seq) = raw.rsplit_once('.').ok_or_else(bad)?;
    let seq = seq
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| seq.parse::<i64>().ok())
        .flatten()
        .filter(|s| *s > 0)
        .ok_or_else(bad)?;
    let hlc = Hlc::parse(hlc).map_err(|_| bad())?;
    Ok(HistoryKey { hlc, seq })
}

impl HistoryParams {
    pub fn check(&self) -> Result<Option<HistoryKey>, FieldError> {
        self.before.as_deref().map(parse_history_cursor).transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::Uri;
    use serde_json::json;

    const HLC: &str = "1783242000250.00003";

    fn check(before: &str) -> Result<Option<HistoryKey>, FieldError> {
        HistoryParams {
            before: Some(before.to_owned()),
        }
        .check()
    }

    #[test]
    fn history_cursor_roundtrip() {
        let raw = format!("{HLC}.412");
        let key = check(&raw).unwrap().unwrap();
        assert_eq!(key.seq, 412);
        assert_eq!(key.hlc, Hlc::parse(HLC).unwrap());
        assert_eq!(history_cursor(&key), raw);
        assert!(HistoryParams { before: None }.check().unwrap().is_none());
    }

    #[test]
    fn history_cursor_rejected() {
        for raw in [
            "178324200025000003".to_owned(),
            format!("{}.5", &HLC[1..]),
            format!("{HLC}.0"),
            format!("{HLC}.-4"),
            format!("{HLC}.x"),
            format!("{HLC}."),
            format!("{HLC}.{}", "9".repeat(22)),
            format!("{HLC}.+5"),
        ] {
            assert!(check(&raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn unknown_param_rejected() {
        let uri: Uri = "/x?before=a&extra=1".parse().unwrap();
        assert!(Query::<HistoryParams>::try_from_uri(&uri).is_err());
        let ok: Uri = "/x?before=a".parse().unwrap();
        assert!(Query::<HistoryParams>::try_from_uri(&ok).is_ok());
    }

    #[test]
    fn event_json_shape() {
        let entry = HistoryEntry {
            at: 1_783_242_000_250,
            device: "cloud".into(),
            merged: false,
            event: HistoryEvent::AliasAdded {
                alias: "Alder".into(),
            },
        };
        assert_eq!(
            serde_json::to_value(&entry).unwrap(),
            json!({"at": 1_783_242_000_250_i64, "device": "cloud", "merged": false,
                   "kind": "alias_added", "alias": "Alder"})
        );
        let merged = HistoryEntry {
            event: HistoryEvent::Merged,
            ..entry
        };
        assert_eq!(serde_json::to_value(&merged).unwrap()["kind"], "merged");
        for (event, kind) in [
            (HistoryEvent::Closed, "closed"),
            (HistoryEvent::Reopened, "reopened"),
        ] {
            let entry = HistoryEntry {
                event,
                ..merged.clone()
            };
            assert_eq!(
                serde_json::to_value(&entry).unwrap(),
                json!({"at": 1_783_242_000_250_i64, "device": "cloud", "merged": false,
                       "kind": kind})
            );
        }
    }

    #[test]
    fn closed_on_is_left_out_when_absent() {
        let mut node = NodeDetail {
            handle: "n:aaaaaa".into(),
            name: "Alder".into(),
            node_type: NodeType::OpenThread,
            summary: None,
            closed_on: None,
            aliases: vec![],
            links: vec![],
            redirected_from: None,
        };
        assert!(
            serde_json::to_value(&node)
                .unwrap()
                .get("closed_on")
                .is_none()
        );
        node.closed_on = Some("2026-12-31".into());
        assert_eq!(
            serde_json::to_value(&node).unwrap()["closed_on"],
            "2026-12-31"
        );
    }
}
