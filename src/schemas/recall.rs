use rmcp::schemars;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::FieldError;
use crate::domain::types::{
    MAX_FOCUS, MAX_QUERY, RECALL_DEFAULT_CHARS, RECALL_MAX_CHARS, RECALL_MIN_CHARS,
};
use crate::domain::{Author, DocKind, ErrorCode, NodeType};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecallInput {
    /// What to look for, in the user's words; any language.
    pub query: String,
    /// Up to 5 node handles ("n:...") to center the search on.
    #[serde(default)]
    pub focus: Vec<String>,
    /// Output size in characters; default 20000, clamped to 2000-48000.
    pub max_chars: Option<u32>,
}

impl RecallInput {
    pub fn max_chars(&self) -> u32 {
        self.max_chars
            .unwrap_or(RECALL_DEFAULT_CHARS)
            .clamp(RECALL_MIN_CHARS, RECALL_MAX_CHARS)
    }

    pub fn check(&self) -> Result<(), Vec<FieldError>> {
        let mut issues = Vec::new();
        let n = self.query.chars().count();
        if self.query.trim().is_empty() {
            issues.push(field(
                "query",
                ErrorCode::Empty,
                "query must not be empty".into(),
            ));
        } else if n > MAX_QUERY {
            let msg = format!("query is {n} chars, max {MAX_QUERY}");
            issues.push(field("query", ErrorCode::TooLong, msg));
        }
        if self.focus.len() > MAX_FOCUS {
            let msg = format!("focus has {} handles, max {MAX_FOCUS}", self.focus.len());
            issues.push(field("focus", ErrorCode::TooMany, msg));
        }
        if issues.is_empty() {
            Ok(())
        } else {
            Err(issues)
        }
    }
}

fn field(path: &str, code: ErrorCode, message: String) -> FieldError {
    FieldError {
        path: path.to_owned(),
        code,
        message,
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecallNode {
    pub handle: String,
    pub name: String,
    pub node_type: NodeType,
    pub aliases: Vec<String>,
    pub summary: Option<String>,
    /// UTC date, only for a closed thread.
    pub closed_on: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecallLink {
    pub from_handle: String,
    pub from_name: String,
    pub edge_type: String,
    pub to_handle: String,
    pub to_name: String,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecallDoc {
    pub handle: String,
    pub date: String,
    pub kind: DocKind,
    pub author: Author,
    pub client: String,
    pub lang: String,
    pub node_names: Vec<String>,
    pub text: String,
    pub anchor: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SemanticState {
    On,
    Pending,
    Off,
}

impl SemanticState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Pending => "pending",
            Self::Off => "off",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecallOutput {
    pub max_chars: u32,
    pub nodes: Vec<RecallNode>,
    /// The first `forced_nodes` entries of `nodes` are pins and `focus` nodes.
    pub forced_nodes: u32,
    pub links: Vec<RecallLink>,
    pub docs: Vec<RecallDoc>,
    pub beyond_caps: u32,
    pub semantic: SemanticState,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(query: &str, focus: usize, max_chars: Option<u32>) -> RecallInput {
        RecallInput {
            query: query.to_owned(),
            focus: vec!["n:abcdef".to_owned(); focus],
            max_chars,
        }
    }

    #[test]
    fn max_chars_default_and_clamp() {
        assert_eq!(input("a", 0, None).max_chars(), 20_000);
        assert_eq!(input("a", 0, Some(1)).max_chars(), 2_000);
        assert_eq!(input("a", 0, Some(99_999)).max_chars(), 48_000);
        assert_eq!(input("a", 0, Some(5_000)).max_chars(), 5_000);
    }

    #[test]
    fn check_query_and_focus_limits() {
        assert!(input("pottery", 5, None).check().is_ok());
        assert!(input(&"ñ".repeat(1_000), 0, None).check().is_ok());
        let codes = |i: RecallInput| -> Vec<(String, ErrorCode)> {
            i.check()
                .unwrap_err()
                .into_iter()
                .map(|f| (f.path, f.code))
                .collect()
        };
        assert_eq!(
            codes(input("  ", 0, None)),
            [("query".into(), ErrorCode::Empty)]
        );
        assert_eq!(
            codes(input(&"ñ".repeat(1_001), 6, None)),
            [
                ("query".into(), ErrorCode::TooLong),
                ("focus".into(), ErrorCode::TooMany)
            ]
        );
    }

    #[test]
    fn unknown_fields_rejected_and_focus_defaults() {
        let ok: RecallInput = serde_json::from_str(r#"{"query":"x"}"#).unwrap();
        assert!(ok.focus.is_empty() && ok.max_chars.is_none());
        assert!(serde_json::from_str::<RecallInput>(r#"{"query":"x","extra":1}"#).is_err());
    }
}
