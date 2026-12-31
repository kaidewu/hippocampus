use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::validate::{ErrorCode, Issue};

pub const MAX_TEXT: usize = 50_000;
pub const MAX_NAME: usize = 200;
pub const MAX_ALIASES: usize = 20;
pub const MAX_SUMMARY: usize = 2_000;
pub const MAX_NOTE: usize = 500;
pub const MAX_ENTITIES: usize = 50;
pub const MAX_LINKS: usize = 100;
pub const MAX_CLIENT: usize = 64;
pub const MAX_EDGE_TYPE: usize = 40;
pub const MAX_QUERY: usize = 1_000;
pub const MAX_PERSONA: usize = 1_500;
pub const BRIEF_CAP: usize = 20_000;
pub const MAX_FOCUS: usize = 5;
pub const RECALL_DEFAULT_CHARS: u32 = 20_000;
pub const RECALL_MIN_CHARS: u32 = 2_000;
pub const RECALL_MAX_CHARS: u32 = 48_000;

macro_rules! closed_enum {
    ($name:ident { $($variant:ident = $s:literal),+ $(,)? }) => {
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(&self) -> &'static str {
                match self { $($name::$variant => $s),+ }
            }
        }

        impl FromStr for $name {
            type Err = Issue;

            fn from_str(s: &str) -> Result<Self, Issue> {
                match s {
                    $($s => Ok($name::$variant),)+
                    _ => Err(Issue::new(
                        ErrorCode::UnknownType,
                        format!("unknown {} {s:?}", stringify!($name)),
                    )),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NodeType {
    #[serde(rename = "Self")]
    Self_,
    Person,
    Place,
    Event,
    Theme,
    Emotion,
    Goal,
    OpenThread,
    Value,
    Term,
    Routine,
    Health,
    Item,
    Brand,
}

closed_enum!(NodeType {
    Self_ = "Self", Person = "Person", Place = "Place", Event = "Event", Theme = "Theme",
    Emotion = "Emotion", Goal = "Goal", OpenThread = "OpenThread", Value = "Value",
    Term = "Term", Routine = "Routine", Health = "Health", Item = "Item", Brand = "Brand",
});

impl NodeType {
    pub fn proper_name(&self) -> bool {
        matches!(
            self,
            NodeType::Self_ | NodeType::Person | NodeType::Place | NodeType::Brand | NodeType::Term
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonaSection {
    Profile,
    Identity,
    IdeologyValues,
    TastesLikes,
    DislikesBoundaries,
    CommunicationPatterns,
}

closed_enum!(PersonaSection {
    Profile = "profile", Identity = "identity", IdeologyValues = "ideology_values",
    TastesLikes = "tastes_likes", DislikesBoundaries = "dislikes_boundaries",
    CommunicationPatterns = "communication_patterns",
});

impl PersonaSection {
    pub fn agent_writable(self) -> bool {
        self != PersonaSection::Profile
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocKind {
    Reflection,
    Journal,
    Analysis,
}

closed_enum!(DocKind { Reflection = "reflection", Journal = "journal", Analysis = "analysis" });

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThreadStatus {
    Open,
    Closed,
}

closed_enum!(ThreadStatus { Open = "open", Closed = "closed" });

/// The user's last statement about an open thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadStatement {
    pub status: ThreadStatus,
    pub at_ms: i64,
}

impl ThreadStatement {
    /// UTC date, only for a closed thread.
    pub fn closed_on(&self) -> Option<String> {
        (self.status == ThreadStatus::Closed).then(|| utc_day(self.at_ms))
    }
}

/// UTC `YYYY-MM-DD`, or `?` when out of range.
pub fn utc_day(at_ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at_ms)
        .map_or_else(|| "?".to_owned(), |t| t.date_naive().to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Author {
    User,
    Agent,
}

closed_enum!(Author { User = "user", Agent = "agent" });

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginalEntity {
    Node,
    Edge,
    Document,
}

closed_enum!(OriginalEntity { Node = "node", Edge = "edge", Document = "document" });

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentOwner {
    Node,
    Document,
}

closed_enum!(AttachmentOwner { Node = "node", Document = "document" });

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginalField {
    Name,
    Summary,
    Note,
    NoteMerged,
    Text,
}

closed_enum!(OriginalField {
    Name = "name", Summary = "summary", Note = "note", NoteMerged = "note_merged", Text = "text",
});

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct LangTag(String);

impl LangTag {
    pub fn new(s: &str) -> Result<Self, Issue> {
        let ok = s == "und" || (s.len() == 2 && s.bytes().all(|b| b.is_ascii_lowercase()));
        if !ok {
            return Err(Issue::new(
                ErrorCode::InvalidValue,
                format!("lang {s:?} must be two lowercase letters or \"und\""),
            ));
        }
        Ok(Self(s.to_owned()))
    }

    pub fn und() -> Self {
        Self("und".to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for LangTag {
    type Error = Issue;

    fn try_from(s: String) -> Result<Self, Issue> {
        Self::new(&s)
    }
}

impl From<LangTag> for String {
    fn from(t: LangTag) -> String {
        t.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct EdgeType(String);

impl EdgeType {
    pub fn new(s: &str) -> Result<Self, Issue> {
        let b = s.as_bytes();
        let ok = (2..=MAX_EDGE_TYPE).contains(&b.len())
            && b[0].is_ascii_lowercase()
            && b[1..]
                .iter()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_');
        if !ok {
            return Err(Issue::new(
                ErrorCode::InvalidValue,
                format!("edge type {s:?} must match ^[a-z][a-z0-9_]{{1,39}}$"),
            ));
        }
        Ok(Self(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for EdgeType {
    type Error = Issue;

    fn try_from(s: String) -> Result<Self, Issue> {
        Self::new(&s)
    }
}

impl From<EdgeType> for String {
    fn from(t: EdgeType) -> String {
        t.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persona_section_basics() {
        let keys: Vec<_> = PersonaSection::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(
            keys,
            [
                "profile",
                "identity",
                "ideology_values",
                "tastes_likes",
                "dislikes_boundaries",
                "communication_patterns"
            ]
        );
        for s in PersonaSection::ALL {
            assert_eq!(s.as_str().parse::<PersonaSection>().unwrap(), *s);
            let json = serde_json::to_string(s).unwrap();
            assert_eq!(json, format!("\"{}\"", s.as_str()));
        }
        assert!("mood".parse::<PersonaSection>().is_err());
        let writable: Vec<_> = PersonaSection::ALL
            .iter()
            .filter(|s| !s.agent_writable())
            .collect();
        assert_eq!(writable, [&PersonaSection::Profile]);
    }

    #[test]
    fn node_type_round_trips_all_fourteen() {
        assert_eq!(NodeType::ALL.len(), 14);
        for t in NodeType::ALL {
            assert_eq!(t.as_str().parse::<NodeType>().unwrap(), *t);
            let json = serde_json::to_string(t).unwrap();
            assert_eq!(json, format!("\"{}\"", t.as_str()));
            assert_eq!(serde_json::from_str::<NodeType>(&json).unwrap(), *t);
        }
    }

    #[test]
    fn node_type_rejects_unknown_and_wrong_case() {
        for s in ["person", "Formulation", ""] {
            assert_eq!(
                s.parse::<NodeType>().unwrap_err().code,
                ErrorCode::UnknownType
            );
        }
    }

    #[test]
    fn proper_name_set() {
        let set: Vec<_> = NodeType::ALL
            .iter()
            .filter(|t| t.proper_name())
            .copied()
            .collect();
        assert_eq!(
            set,
            [
                NodeType::Self_,
                NodeType::Person,
                NodeType::Place,
                NodeType::Term,
                NodeType::Brand
            ]
        );
    }

    #[test]
    fn doc_kind_and_author_parse() {
        assert_eq!("journal".parse::<DocKind>().unwrap(), DocKind::Journal);
        assert!("Journal".parse::<DocKind>().is_err());
        assert_eq!("agent".parse::<Author>().unwrap(), Author::Agent);
    }

    #[test]
    fn original_enums_round_trip() {
        let entities: Vec<_> = OriginalEntity::ALL.iter().map(|e| e.as_str()).collect();
        assert_eq!(entities, ["node", "edge", "document"]);
        for e in OriginalEntity::ALL {
            assert_eq!(e.as_str().parse::<OriginalEntity>().unwrap(), *e);
            let json = serde_json::to_string(e).unwrap();
            assert_eq!(json, format!("\"{}\"", e.as_str()));
            assert_eq!(serde_json::from_str::<OriginalEntity>(&json).unwrap(), *e);
        }
        let fields: Vec<_> = OriginalField::ALL.iter().map(|f| f.as_str()).collect();
        assert_eq!(fields, ["name", "summary", "note", "note_merged", "text"]);
        for f in OriginalField::ALL {
            assert_eq!(f.as_str().parse::<OriginalField>().unwrap(), *f);
            let json = serde_json::to_string(f).unwrap();
            assert_eq!(json, format!("\"{}\"", f.as_str()));
            assert_eq!(serde_json::from_str::<OriginalField>(&json).unwrap(), *f);
        }
        assert!("title".parse::<OriginalField>().is_err());
        assert!("persona".parse::<OriginalEntity>().is_err());
    }

    #[test]
    fn attachment_owner_round_trips() {
        let owners: Vec<_> = AttachmentOwner::ALL.iter().map(|o| o.as_str()).collect();
        assert_eq!(owners, ["node", "document"]);
        for o in AttachmentOwner::ALL {
            assert_eq!(o.as_str().parse::<AttachmentOwner>().unwrap(), *o);
            let json = serde_json::to_string(o).unwrap();
            assert_eq!(json, format!("\"{}\"", o.as_str()));
            assert_eq!(serde_json::from_str::<AttachmentOwner>(&json).unwrap(), *o);
        }
        assert!("edge".parse::<AttachmentOwner>().is_err());
    }

    #[test]
    fn lang_tag_rules() {
        for ok in ["en", "es", "und"] {
            assert!(LangTag::new(ok).is_ok());
        }
        for bad in ["EN", "eng", "e", "", "u1"] {
            assert!(LangTag::new(bad).is_err());
        }
    }

    #[test]
    fn edge_type_rules() {
        assert!(EdgeType::new("friend_of").is_ok());
        assert!(EdgeType::new(&format!("a{}", "b".repeat(39))).is_ok());
        for bad in [
            "Friend",
            "a",
            "1abc",
            &format!("a{}", "b".repeat(40)),
            "a-b",
        ] {
            assert_eq!(
                EdgeType::new(bad).unwrap_err().code,
                ErrorCode::InvalidValue
            );
        }
    }

    #[test]
    fn closed_on_only_for_a_closed_thread() {
        let at = |status, at_ms| ThreadStatement { status, at_ms }.closed_on();
        assert_eq!(at(ThreadStatus::Open, 0), None);
        assert_eq!(
            at(ThreadStatus::Closed, 86_399_999),
            Some("1970-01-01".to_owned())
        );
        assert_eq!(at(ThreadStatus::Closed, i64::MAX), Some("?".to_owned()));
    }
}
