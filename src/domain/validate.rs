use std::fmt;

use chrono::NaiveDate;

use super::types::{
    DocKind, MAX_ALIASES, MAX_ENTITIES, MAX_LINKS, MAX_NAME, MAX_NOTE, MAX_PERSONA, MAX_SUMMARY,
    MAX_TEXT,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
    Empty,
    TooLong,
    TooMany,
    InvalidChars,
    UnknownType,
    InvalidValue,
    KindNotAllowed,
    InvalidDate,
    FieldWithoutText,
    EmptyWrite,
    InvalidHandle,
    UnknownHandle,
    AmbiguousHandle,
    TypeMismatch,
    UnresolvedLink,
    AmbiguousLink,
    SelfLink,
    DuplicateEntity,
    OffsetOutOfRange,
    UserOnly,
    UnknownSection,
    Forgotten,
    NotForgettable,
    Changed,
    Unsupported,
    SameNode,
    NotMergeable,
    UnknownThread,
}

impl ErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCode::SameNode => "same_node",
            ErrorCode::NotMergeable => "not_mergeable",
            ErrorCode::Empty => "empty",
            ErrorCode::TooLong => "too_long",
            ErrorCode::TooMany => "too_many",
            ErrorCode::InvalidChars => "invalid_chars",
            ErrorCode::UnknownType => "unknown_type",
            ErrorCode::InvalidValue => "invalid_value",
            ErrorCode::KindNotAllowed => "kind_not_allowed",
            ErrorCode::InvalidDate => "invalid_date",
            ErrorCode::FieldWithoutText => "field_without_text",
            ErrorCode::EmptyWrite => "empty_write",
            ErrorCode::InvalidHandle => "invalid_handle",
            ErrorCode::UnknownHandle => "unknown_handle",
            ErrorCode::AmbiguousHandle => "ambiguous_handle",
            ErrorCode::TypeMismatch => "type_mismatch",
            ErrorCode::UnresolvedLink => "unresolved_link",
            ErrorCode::AmbiguousLink => "ambiguous_link",
            ErrorCode::SelfLink => "self_link",
            ErrorCode::DuplicateEntity => "duplicate_entity",
            ErrorCode::OffsetOutOfRange => "offset_out_of_range",
            ErrorCode::UserOnly => "user_only",
            ErrorCode::UnknownSection => "unknown_section",
            ErrorCode::Forgotten => "forgotten",
            ErrorCode::NotForgettable => "not_forgettable",
            ErrorCode::Changed => "changed",
            ErrorCode::Unsupported => "unsupported",
            ErrorCode::UnknownThread => "unknown_thread",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct Issue {
    pub code: ErrorCode,
    pub message: String,
}

impl Issue {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

type Check = Result<(), Issue>;

fn bounded(field: &str, s: &str, max: usize) -> Check {
    match s.chars().count() {
        0 => Err(Issue::new(
            ErrorCode::Empty,
            format!("{field} must not be empty"),
        )),
        n if n > max => Err(Issue::new(
            ErrorCode::TooLong,
            format!("{field} is {n} chars, max {max}"),
        )),
        _ => Ok(()),
    }
}

fn label(field: &str, s: &str, max: usize) -> Check {
    let s = s.trim();
    bounded(field, s, max)?;
    if s.chars().any(char::is_control) {
        return Err(Issue::new(
            ErrorCode::InvalidChars,
            format!("{field} must not contain control characters"),
        ));
    }
    Ok(())
}

pub fn check_text(norm: &str) -> Check {
    bounded("text", norm, MAX_TEXT)
}

pub fn check_name(s: &str) -> Check {
    label("name", s, MAX_NAME)
}

pub fn check_alias(s: &str) -> Check {
    label("alias", s, MAX_NAME)
}

pub fn check_summary(s: &str) -> Check {
    bounded("summary", s, MAX_SUMMARY).map_err(|mut i| {
        if i.code == ErrorCode::TooLong {
            i.message.push_str("; rewrite and condense, do not append");
        }
        i
    })
}

pub fn check_persona(s: &str) -> Check {
    bounded("content", s, MAX_PERSONA).map_err(|mut i| {
        if i.code == ErrorCode::TooLong {
            i.message.push_str("; rewrite and condense, do not append");
        }
        i
    })
}

pub fn check_note(s: &str) -> Check {
    bounded("note", s, MAX_NOTE)
}

fn count(field: &str, n: usize, max: usize) -> Check {
    if n > max {
        return Err(Issue::new(
            ErrorCode::TooMany,
            format!("{field}: {n} given, max {max}"),
        ));
    }
    Ok(())
}

pub fn check_alias_count(n: usize) -> Check {
    count("aliases", n, MAX_ALIASES)
}

pub fn check_entity_count(n: usize) -> Check {
    count("entities", n, MAX_ENTITIES)
}

pub fn check_link_count(n: usize) -> Check {
    count("links", n, MAX_LINKS)
}

pub fn check_kind(kind: DocKind) -> Check {
    if kind == DocKind::Analysis {
        return Err(Issue::new(
            ErrorCode::KindNotAllowed,
            "kind \"analysis\" cannot be written through remember",
        ));
    }
    Ok(())
}

pub fn check_offset(offset: usize, text_chars: usize) -> Check {
    if offset >= text_chars {
        return Err(Issue::new(
            ErrorCode::OffsetOutOfRange,
            format!("offset {offset} is not below text length {text_chars}"),
        ));
    }
    Ok(())
}

pub fn check_occurred_at(s: &str) -> Check {
    let bad = || {
        Issue::new(
            ErrorCode::InvalidDate,
            format!("occurred_at {s:?} must be YYYY, YYYY-MM or YYYY-MM-DD, years 1900-2100"),
        )
    };
    let parts: Vec<&str> = s.split('-').collect();
    let widths = [4, 2, 2];
    if parts.len() > 3
        || parts
            .iter()
            .zip(widths)
            .any(|(p, w)| p.len() != w || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(bad());
    }
    let num = |i: usize, default: u32| parts.get(i).map_or(default, |p| p.parse().unwrap_or(0));
    let year = num(0, 0) as i32;
    if !(1900..=2100).contains(&year)
        || NaiveDate::from_ymd_opt(year, num(1, 1), num(2, 1)).is_none()
    {
        return Err(bad());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(r: Check) -> ErrorCode {
        r.unwrap_err().code
    }

    #[test]
    fn name_lengths_and_control_chars() {
        assert_eq!(code(check_name("")), ErrorCode::Empty);
        assert_eq!(code(check_name("   ")), ErrorCode::Empty);
        assert!(check_name("a").is_ok());
        assert!(check_name(&"a".repeat(200)).is_ok());
        assert_eq!(code(check_name(&"a".repeat(201))), ErrorCode::TooLong);
        assert_eq!(code(check_name("Ana\nRuiz")), ErrorCode::InvalidChars);
        assert_eq!(code(check_alias("A\tB")), ErrorCode::InvalidChars);
    }

    #[test]
    fn name_counts_chars_not_bytes() {
        assert!(check_name(&"\u{e9}".repeat(200)).is_ok());
    }

    #[test]
    fn summary_cap_says_condense() {
        assert!(check_summary(&"a".repeat(2000)).is_ok());
        let issue = check_summary(&"a".repeat(2001)).unwrap_err();
        assert_eq!(issue.code, ErrorCode::TooLong);
        assert!(issue.message.contains("condense"));
    }

    #[test]
    fn text_note_and_counts() {
        assert!(check_text(&"a".repeat(50_000)).is_ok());
        assert_eq!(code(check_text(&"a".repeat(50_001))), ErrorCode::TooLong);
        assert_eq!(code(check_text("")), ErrorCode::Empty);
        assert!(check_note(&"a".repeat(500)).is_ok());
        assert_eq!(code(check_note(&"a".repeat(501))), ErrorCode::TooLong);
        assert!(check_alias_count(20).is_ok());
        assert_eq!(code(check_alias_count(21)), ErrorCode::TooMany);
        assert!(check_entity_count(50).is_ok());
        assert_eq!(code(check_entity_count(51)), ErrorCode::TooMany);
        assert!(check_link_count(100).is_ok());
        assert_eq!(code(check_link_count(101)), ErrorCode::TooMany);
    }

    #[test]
    fn occurred_at_forms() {
        for ok in ["2026", "2026-09", "2026-09-14", "1900", "2100-12-31"] {
            assert!(check_occurred_at(ok).is_ok(), "{ok}");
        }
        for bad in [
            "2026-02-30",
            "2026-13",
            "1899",
            "2101",
            "26-1-1",
            "",
            "2026-9",
            "2026-09-14-1",
        ] {
            assert_eq!(
                code(check_occurred_at(bad)),
                ErrorCode::InvalidDate,
                "{bad}"
            );
        }
    }

    #[test]
    fn analysis_kind_not_allowed() {
        assert_eq!(
            code(check_kind(DocKind::Analysis)),
            ErrorCode::KindNotAllowed
        );
        assert!(check_kind(DocKind::Reflection).is_ok());
        assert!(check_kind(DocKind::Journal).is_ok());
    }

    #[test]
    fn persona_bounds_count_chars() {
        assert!(check_persona(&"a".repeat(1_500)).is_ok());
        assert!(check_persona(&"é".repeat(1_500)).is_ok());
        let long = check_persona(&"a".repeat(1_501)).unwrap_err();
        assert_eq!(long.code, ErrorCode::TooLong);
        assert!(long.message.contains("condense"));
        assert_eq!(code(check_persona("")), ErrorCode::Empty);
    }

    #[test]
    fn offset_bounds() {
        assert!(check_offset(0, 10).is_ok());
        assert!(check_offset(9, 10).is_ok());
        assert_eq!(code(check_offset(10, 10)), ErrorCode::OffsetOutOfRange);
    }

    #[test]
    fn error_codes_are_snake_case() {
        assert_eq!(ErrorCode::OffsetOutOfRange.as_str(), "offset_out_of_range");
        assert_eq!(ErrorCode::UserOnly.as_str(), "user_only");
        assert_eq!(ErrorCode::UnknownSection.as_str(), "unknown_section");
        assert_eq!(
            ErrorCode::FieldWithoutText.to_string(),
            "field_without_text"
        );
    }
}
