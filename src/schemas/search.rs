use chrono::{Datelike, NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};

use super::{FieldError, SemanticState};
use crate::domain::types::{MAX_CLIENT, MAX_QUERY};
use crate::domain::{Author, DocKind, ErrorCode, LangTag, NodeType};
use crate::recall::filter::SearchFilter;

const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchParams {
    pub q: String,
    #[serde(rename = "type")]
    pub node_type: Option<NodeType>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub lang: Option<String>,
    pub client: Option<String>,
    pub author: Option<Author>,
}

fn field(path: &str, code: ErrorCode, message: impl Into<String>) -> FieldError {
    FieldError {
        path: path.to_owned(),
        code,
        message: message.into(),
    }
}

pub(super) fn day_start_ms(path: &str, s: &str) -> Result<i64, FieldError> {
    let bad = || {
        field(
            path,
            ErrorCode::InvalidDate,
            "expected YYYY-MM-DD, 1900-2100",
        )
    };
    let date = NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| bad())?;
    if s.len() != 10 || !(1900..=2100).contains(&date.year()) {
        return Err(bad());
    }
    Ok(date.and_time(NaiveTime::MIN).and_utc().timestamp_millis())
}

impl SearchParams {
    pub fn query(&self) -> &str {
        self.q.trim()
    }

    pub fn check(&self) -> Result<SearchFilter, Vec<FieldError>> {
        let mut issues = Vec::new();
        let n = self.q.chars().count();
        if self.query().is_empty() {
            issues.push(field("q", ErrorCode::Empty, "q must not be empty"));
        } else if n > MAX_QUERY {
            issues.push(field("q", ErrorCode::TooLong, "q is too long"));
        }
        let mut date = |path: &str, v: &Option<String>| {
            v.as_deref()
                .and_then(|s| day_start_ms(path, s).map_err(|e| issues.push(e)).ok())
        };
        let from_ms = date("from", &self.from);
        let to_ms = date("to", &self.to).map(|t| t + DAY_MS);
        if from_ms.zip(to_ms).is_some_and(|(f, t)| f >= t) {
            issues.push(field("to", ErrorCode::InvalidValue, "to is before from"));
        }
        if let Some(lang) = &self.lang
            && let Err(issue) = LangTag::new(lang)
        {
            issues.push(field("lang", issue.code, issue.message));
        }
        if let Some(client) = &self.client
            && (client.is_empty()
                || client.chars().count() > MAX_CLIENT
                || !client.chars().all(|c| c.is_ascii_graphic() || c == ' '))
        {
            issues.push(field("client", ErrorCode::InvalidValue, "invalid client"));
        }
        if !issues.is_empty() {
            return Err(issues);
        }
        Ok(SearchFilter {
            node_type: self.node_type,
            from_ms,
            to_ms,
            lang: self.lang.clone(),
            author: self.author,
            client: self.client.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchNode {
    pub handle: String,
    pub name: String,
    pub node_type: NodeType,
    pub aliases: Vec<String>,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchDoc {
    pub handle: String,
    pub date: String,
    pub kind: DocKind,
    pub author: Author,
    pub client: String,
    pub lang: String,
    pub node_names: Vec<String>,
    pub excerpt: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchResponse {
    pub nodes: Vec<SearchNode>,
    pub docs: Vec<SearchDoc>,
    pub beyond_caps: u32,
    pub semantic: SemanticState,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchFacets {
    pub clients: Vec<String>,
    pub langs: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::Uri;

    fn params(q: &str) -> SearchParams {
        SearchParams {
            q: q.to_owned(),
            node_type: None,
            from: None,
            to: None,
            lang: None,
            client: None,
            author: None,
        }
    }

    fn failures(p: &SearchParams) -> Vec<(String, ErrorCode)> {
        p.check()
            .unwrap_err()
            .into_iter()
            .map(|f| (f.path, f.code))
            .collect()
    }

    fn at(path: &str, code: ErrorCode) -> Vec<(String, ErrorCode)> {
        vec![(path.to_owned(), code)]
    }

    #[test]
    fn params_check_ok_and_errors() {
        assert!(params("pottery").check().is_ok());
        assert!(params(&"ñ".repeat(1_000)).check().is_ok());
        assert_eq!(failures(&params("  ")), at("q", ErrorCode::Empty));
        let long = params(&"ñ".repeat(1_001));
        assert_eq!(failures(&long), at("q", ErrorCode::TooLong));
        let mut p = params("x");
        p.from = Some("2026-13-01".into());
        assert_eq!(failures(&p), at("from", ErrorCode::InvalidDate));
        p.from = Some("2026-08-10".into());
        p.to = Some("2026-08-09".into());
        assert_eq!(failures(&p), at("to", ErrorCode::InvalidValue));
        p.to = Some("2026-08-10".into());
        assert!(p.check().is_ok());
        let mut p = params("x");
        p.lang = Some("eng".into());
        assert_eq!(failures(&p), at("lang", ErrorCode::InvalidValue));
        p.lang = None;
        p.client = Some("c".repeat(65));
        assert_eq!(failures(&p), at("client", ErrorCode::InvalidValue));
        p.client = Some("bad\u{7}client".into());
        assert_eq!(failures(&p), at("client", ErrorCode::InvalidValue));
    }

    #[test]
    fn unknown_and_repeated_keys_rejected() {
        let parse = |q: &str| {
            let uri: Uri = format!("/api/search?{q}").parse().unwrap();
            Query::<SearchParams>::try_from_uri(&uri).map(|q| q.0)
        };
        assert!(parse("q=pottery&type=Place&author=agent").is_ok());
        assert!(parse("q=a&extra=1").is_err());
        assert!(parse("q=a&lang=en&lang=es").is_err());
        assert!(parse("q=a&type=place").is_err());
        assert!(parse("type=Place").is_err());
    }
}
