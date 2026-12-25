use serde::{Deserialize, Serialize};

use super::FieldError;
use super::library::{TextKey, encode, page_at};
use crate::domain::{Author, DocKind, ErrorCode};
use crate::storage::{PageAt, TimelineRow};

const UNDATED: &str = "undated";

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PeriodsParams {
    pub year: Option<String>,
    pub node: Option<String>,
    pub person: Option<String>,
    pub place: Option<String>,
    pub emotion: Option<String>,
    pub theme: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoriesParams {
    pub period: String,
    pub after: Option<String>,
    pub before: Option<String>,
    pub node: Option<String>,
    pub person: Option<String>,
    pub place: Option<String>,
    pub emotion: Option<String>,
    pub theme: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChoicesParams {
    pub node: Option<String>,
}

fn invalid(path: &str) -> FieldError {
    FieldError {
        path: path.to_owned(),
        code: ErrorCode::InvalidValue,
        message: "invalid value".to_owned(),
    }
}

fn digits(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit())
}

/// Page handles for the given bare keys; the service resolves and validates them.
fn handles<const N: usize>(keys: [&Option<String>; N]) -> Vec<String> {
    keys.iter()
        .filter_map(|k| k.as_deref())
        .map(|k| format!("n:{k}"))
        .collect()
}

impl PeriodsParams {
    pub fn check(&self) -> Result<(Option<&str>, Vec<String>), FieldError> {
        let year = self.year.as_deref();
        if year.is_some_and(|y| !digits(y, 4)) {
            return Err(invalid("year"));
        }
        let scope = [
            &self.node,
            &self.person,
            &self.place,
            &self.emotion,
            &self.theme,
        ];
        Ok((year, handles(scope)))
    }
}

impl MemoriesParams {
    pub fn check(&self) -> Result<(&str, Vec<String>, PageAt), FieldError> {
        let period = self.period.as_str();
        let dated = match period.split_once('-') {
            _ if period == UNDATED => false,
            None if digits(period, 4) => true,
            Some((y, m)) if digits(y, 4) && digits(m, 2) && ("01"..="12").contains(&m) => true,
            _ => return Err(invalid("period")),
        };
        let kind = if dated {
            TextKey::DocLabel
        } else {
            TextKey::None
        };
        let at = page_at(&self.after, &self.before, kind)?;
        let scope = [
            &self.node,
            &self.person,
            &self.place,
            &self.emotion,
            &self.theme,
        ];
        Ok((period, handles(scope), at))
    }
}

impl ChoicesParams {
    pub fn check(&self) -> Option<String> {
        handles([&self.node]).pop()
    }
}

pub fn timeline_cursor(period: &str, row: &TimelineRow) -> String {
    let text = row.occurred_at.as_deref().filter(|_| period != UNDATED);
    encode(row.created_at, row.id, text)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PeriodCount {
    pub period: String,
    pub total: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TimelinePeriods {
    pub periods: Vec<PeriodCount>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TimelineMemory {
    pub handle: String,
    pub occurred_at: Option<String>,
    pub saved_at: i64,
    pub kind: DocKind,
    pub author: Author,
    pub client: String,
    pub lang: String,
    pub preview: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TimelineChoices {
    pub pages: Vec<super::EntityRef>,
}
