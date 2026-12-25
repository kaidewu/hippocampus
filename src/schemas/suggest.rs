use serde::{Deserialize, Serialize};

use super::FieldError;
use crate::domain::types::MAX_NAME;
use crate::domain::{ErrorCode, NodeType, fold};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestParams {
    pub q: String,
}

impl SuggestParams {
    pub fn check(&self) -> Result<String, FieldError> {
        let bad = |code, message: &str| FieldError {
            path: "q".to_owned(),
            code,
            message: message.to_owned(),
        };
        let text = self.q.trim();
        if text.chars().count() > MAX_NAME {
            return Err(bad(ErrorCode::TooLong, "q is too long"));
        }
        let folded = fold(text);
        if folded.is_empty() {
            return Err(bad(ErrorCode::Empty, "q must not be empty"));
        }
        if folded.chars().any(char::is_control) {
            return Err(bad(ErrorCode::InvalidChars, "q has control characters"));
        }
        Ok(folded)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SuggestedPage {
    pub handle: String,
    pub name: String,
    pub node_type: NodeType,
    pub alias: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SuggestResponse {
    pub pages: Vec<SuggestedPage>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::Uri;

    fn check(q: &str) -> Result<String, ErrorCode> {
        SuggestParams { q: q.to_owned() }
            .check()
            .map_err(|e| e.code)
    }

    #[test]
    fn check_folds_and_rejects() {
        assert_eq!(check("  Márta   VEGA "), Ok("marta vega".to_owned()));
        assert!(check(&format!("  {}  ", "ñ".repeat(MAX_NAME))).is_ok());
        assert_eq!(check(&"a".repeat(MAX_NAME + 1)), Err(ErrorCode::TooLong));
        assert_eq!(check("   "), Err(ErrorCode::Empty));
        assert_eq!(check("\u{301}"), Err(ErrorCode::Empty));
        assert_eq!(check("a\0b"), Err(ErrorCode::InvalidChars));
    }

    #[test]
    fn missing_repeated_and_unknown_keys_rejected() {
        let parses = |qs: &str| {
            let uri: Uri = format!("/api/suggest?{qs}").parse().unwrap();
            Query::<SuggestParams>::try_from_uri(&uri).is_ok()
        };
        assert!(parses("q=a"));
        for qs in ["", "q=a&q=b", "q=a&extra=1", "q=a&limit=99"] {
            assert!(!parses(qs), "{qs}");
        }
    }
}
