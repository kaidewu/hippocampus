use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::detail::parse_history_cursor;
use super::{DocumentRef, EntityRef, FieldError};
use crate::domain::change::{known_entity, known_op};
use crate::domain::{ErrorCode, Hlc, PersonaSection};
use crate::storage::{ActivityFilter, HistoryKey};

const MAX_MS: i64 = 9_999_999_999_999;
const MAX_FACET: usize = 64;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityParams {
    pub before: Option<String>,
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub entity: Option<String>,
    pub op: Option<String>,
    pub device: Option<String>,
    pub client: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActivitySubject {
    Node {
        node: EntityRef,
    },
    Document {
        document: DocumentRef,
    },
    Link {
        edge_type: String,
        src: Option<EntityRef>,
        dst: Option<EntityRef>,
    },
    Persona {
        section: PersonaSection,
    },
    Conversation {
        id: Uuid,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActivityEntry {
    pub at: i64,
    pub device: String,
    pub client: Option<String>,
    pub entity: String,
    pub op: String,
    pub forgotten: bool,
    pub subject: Option<ActivitySubject>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActivityPage {
    pub items: Vec<ActivityEntry>,
    pub next: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActivityDevice {
    pub id: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActivityFacets {
    pub devices: Vec<ActivityDevice>,
    pub clients: Vec<String>,
}

fn bad(path: &str, message: &str) -> FieldError {
    FieldError {
        path: path.to_owned(),
        code: ErrorCode::InvalidValue,
        message: message.to_owned(),
    }
}

fn facet(path: &str, v: &Option<String>) -> Result<Option<String>, FieldError> {
    match v {
        None => Ok(None),
        Some(s)
            if (1..=MAX_FACET).contains(&s.chars().count()) && !s.chars().any(char::is_control) =>
        {
            Ok(Some(s.clone()))
        }
        Some(_) => Err(bad(path, "expected 1-64 characters, no control characters")),
    }
}

fn closed(
    path: &str,
    v: &Option<String>,
    known: fn(&str) -> bool,
) -> Result<Option<String>, FieldError> {
    match v {
        None => Ok(None),
        Some(s) if known(s) => Ok(Some(s.clone())),
        Some(_) => Err(bad(path, "unknown value")),
    }
}

impl ActivityParams {
    pub fn check(&self) -> Result<ActivityFilter, FieldError> {
        let from = self.from.unwrap_or(0);
        if !(0..=MAX_MS).contains(&from) {
            return Err(bad("from", "out of range"));
        }
        if let Some(to) = self.to
            && !(from < to && to <= MAX_MS)
        {
            return Err(bad("to", "must be after from"));
        }
        let mut below = HistoryKey {
            hlc: Hlc {
                ms: MAX_MS as u64,
                counter: u16::MAX,
            },
            seq: i64::MAX,
        };
        if let Some(to) = self.to {
            below = HistoryKey {
                hlc: Hlc {
                    ms: to as u64,
                    counter: 0,
                },
                seq: 0,
            };
        }
        if let Some(raw) = &self.before {
            let cursor = parse_history_cursor(raw)?;
            if (cursor.hlc, cursor.seq) < (below.hlc, below.seq) {
                below = cursor;
            }
        }
        Ok(ActivityFilter {
            from: Hlc {
                ms: from as u64,
                counter: 0,
            },
            below,
            entity: closed("entity", &self.entity, known_entity)?,
            op: closed("op", &self.op, known_op)?,
            device: facet("device", &self.device)?,
            client: facet("client", &self.client)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::Uri;

    const HLC: &str = "1783242000250.00003";

    fn params() -> ActivityParams {
        ActivityParams {
            before: None,
            from: None,
            to: None,
            entity: None,
            op: None,
            device: None,
            client: None,
        }
    }

    fn key(ms: u64, counter: u16, seq: i64) -> HistoryKey {
        HistoryKey {
            hlc: Hlc { ms, counter },
            seq,
        }
    }

    #[test]
    fn defaults_are_sentinels() {
        let f = params().check().unwrap();
        assert_eq!(f.from, Hlc::ZERO);
        assert_eq!(f.below, key(MAX_MS as u64, u16::MAX, i64::MAX));
        assert!(f.entity.is_none() && f.device.is_none());
    }

    #[test]
    fn to_is_exclusive_bound() {
        let f = ActivityParams {
            to: Some(1_783_242_000_250),
            ..params()
        }
        .check()
        .unwrap();
        assert_eq!(f.below, key(1_783_242_000_250, 0, 0));
    }

    #[test]
    fn older_of_cursor_and_to_wins() {
        let newer = ActivityParams {
            before: Some(format!("{HLC}.9")),
            to: Some(1_783_242_000_251),
            ..params()
        };
        assert_eq!(newer.check().unwrap().below, key(1_783_242_000_250, 3, 9));
        let older = ActivityParams {
            before: Some(format!("{HLC}.9")),
            to: Some(1_783_242_000_200),
            ..params()
        };
        assert_eq!(older.check().unwrap().below, key(1_783_242_000_200, 0, 0));
    }

    #[test]
    fn rejects_bad_values() {
        let long = Some("x".repeat(65));
        let cases = [
            ActivityParams {
                entity: Some("nope".into()),
                ..params()
            },
            ActivityParams {
                op: Some("nope".into()),
                ..params()
            },
            ActivityParams {
                device: long.clone(),
                ..params()
            },
            ActivityParams {
                client: long,
                ..params()
            },
            ActivityParams {
                client: Some("a\nb".into()),
                ..params()
            },
            ActivityParams {
                device: Some(String::new()),
                ..params()
            },
            ActivityParams {
                from: Some(5),
                to: Some(5),
                ..params()
            },
            ActivityParams {
                from: Some(6),
                to: Some(5),
                ..params()
            },
            ActivityParams {
                from: Some(-1),
                ..params()
            },
            ActivityParams {
                to: Some(MAX_MS + 1),
                ..params()
            },
            ActivityParams {
                before: Some("garbage".into()),
                ..params()
            },
        ];
        for c in cases {
            assert!(c.check().is_err(), "{c:?}");
        }
    }

    #[test]
    fn accepts_known_pairs() {
        let f = ActivityParams {
            entity: Some("document".into()),
            op: Some("redact".into()),
            device: Some("laptop".into()),
            client: Some("claude-code".into()),
            ..params()
        }
        .check()
        .unwrap();
        assert_eq!(f.entity.as_deref(), Some("document"));
        assert_eq!(f.client.as_deref(), Some("claude-code"));
    }

    #[test]
    fn unknown_param_rejected() {
        let uri: Uri = "/x?op=create&extra=1".parse().unwrap();
        assert!(Query::<ActivityParams>::try_from_uri(&uri).is_err());
    }
}
