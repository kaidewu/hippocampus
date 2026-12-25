use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::FieldError;
use super::search::day_start_ms;
use crate::domain::turns::ParsedTranscript;
use crate::domain::{Author, DocKind, ErrorCode, NodeType};
use crate::storage::{
    ConversationRow, DateSort, DocListFilter, DocListRow, NodeListFilter, NodeListRow, NodeSort,
    PageAt, PageKey,
};

const MAX_CURSOR: usize = 1_024;
const MAX_DOC_LABEL: usize = 32;

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NodeSortName {
    #[default]
    Name,
    Newest,
    Oldest,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DateSortName {
    #[default]
    Newest,
    Oldest,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeListParams {
    #[serde(rename = "type")]
    pub node_type: Option<NodeType>,
    pub sort: Option<NodeSortName>,
    pub after: Option<String>,
    pub before: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocListParams {
    pub kind: Option<DocKind>,
    pub author: Option<Author>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub sort: Option<DateSortName>,
    pub after: Option<String>,
    pub before: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConversationListParams {
    pub after: Option<String>,
    pub before: Option<String>,
}

#[derive(Clone, Copy)]
pub(super) enum TextKey {
    None,
    NodeName,
    DocLabel,
}

fn invalid(path: &str, message: &str) -> FieldError {
    FieldError {
        path: path.to_owned(),
        code: ErrorCode::InvalidValue,
        message: message.to_owned(),
    }
}

fn text_ok(kind: TextKey, text: &str) -> bool {
    match kind {
        TextKey::None => false,
        TextKey::NodeName => !text.is_empty() && !text.chars().any(char::is_control),
        TextKey::DocLabel => {
            (1..=MAX_DOC_LABEL).contains(&text.chars().count())
                && text.chars().all(|c| c.is_ascii_graphic() || c == ' ')
        }
    }
}

fn decode(raw: &str, path: &str, kind: TextKey) -> Result<PageKey, FieldError> {
    let bad = || invalid(path, "invalid cursor");
    if raw.chars().count() > MAX_CURSOR {
        return Err(bad());
    }
    let mut parts = raw.splitn(3, '.');
    let ms = parts.next().and_then(|s| s.parse::<i64>().ok());
    let id = parts
        .next()
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|s| Uuid::try_parse(s).ok());
    let text = parts.next();
    let (Some(ms), Some(id)) = (ms, id) else {
        return Err(bad());
    };
    match (kind, text) {
        (TextKey::None, None) => {}
        (TextKey::None, Some(_)) => return Err(bad()),
        (_, Some(t)) if text_ok(kind, t) => {}
        _ => return Err(bad()),
    }
    Ok(PageKey {
        ms,
        id,
        text: text.map(str::to_owned),
    })
}

pub(super) fn page_at(
    after: &Option<String>,
    before: &Option<String>,
    kind: TextKey,
) -> Result<PageAt, FieldError> {
    match (after, before) {
        (None, None) => Ok(PageAt::First),
        (Some(a), None) => decode(a, "after", kind).map(PageAt::After),
        (None, Some(b)) => decode(b, "before", kind).map(PageAt::Before),
        _ => Err(invalid("after", "after and before together")),
    }
}

pub(super) fn encode(ms: i64, id: Uuid, text: Option<&str>) -> String {
    let mut out = format!("{ms}.{}", id.simple());
    if let Some(t) = text {
        out.push('.');
        out.push_str(t);
    }
    out
}

impl NodeListParams {
    pub fn check(&self) -> Result<(NodeListFilter, NodeSort, PageAt), FieldError> {
        let sort = match self.sort.unwrap_or_default() {
            NodeSortName::Name => NodeSort::Name,
            NodeSortName::Newest => NodeSort::Newest,
            NodeSortName::Oldest => NodeSort::Oldest,
        };
        let kind = if matches!(sort, NodeSort::Name) {
            TextKey::NodeName
        } else {
            TextKey::None
        };
        let at = page_at(&self.after, &self.before, kind)?;
        let filter = NodeListFilter {
            node_type: self.node_type,
        };
        Ok((filter, sort, at))
    }
}

impl DocListParams {
    pub fn check(&self) -> Result<(DocListFilter, DateSort, PageAt), FieldError> {
        let day = |path: &str, v: &Option<String>| {
            v.as_deref()
                .map(|s| day_start_ms(path, s))
                .transpose()
                .map_err(|_| invalid(path, "invalid date"))
        };
        let (from, to) = (day("from", &self.from)?, day("to", &self.to)?);
        if from.zip(to).is_some_and(|(f, t)| f > t) {
            return Err(invalid("to", "to is before from"));
        }
        let sort = match self.sort.unwrap_or_default() {
            DateSortName::Newest => DateSort::Newest,
            DateSortName::Oldest => DateSort::Oldest,
        };
        let at = page_at(&self.after, &self.before, TextKey::DocLabel)?;
        let filter = DocListFilter {
            kind: self.kind,
            author: self.author,
            from: self.from.clone(),
            to: self.to.clone(),
            node: None,
        };
        Ok((filter, sort, at))
    }
}

impl ConversationListParams {
    pub fn check(&self) -> Result<PageAt, FieldError> {
        page_at(&self.after, &self.before, TextKey::None)
    }
}

pub fn node_cursor(sort: NodeSort, row: &NodeListRow) -> String {
    let text = matches!(sort, NodeSort::Name).then_some(row.name_norm.as_str());
    encode(row.created_at, row.node.id, text)
}

pub fn doc_cursor(row: &DocListRow) -> String {
    encode(row.created_at, row.doc.id, Some(&row.doc.date_label))
}

pub fn conversation_cursor(row: &ConversationRow) -> String {
    encode(row.sort_ms, row.id, None)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ListPage<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub next: Option<String>,
    pub prev: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibraryNode {
    pub handle: String,
    pub name: String,
    pub node_type: NodeType,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LibraryDoc {
    pub handle: String,
    pub date: String,
    pub kind: DocKind,
    pub author: Author,
    pub client: String,
    pub lang: String,
    pub preview: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ConversationItem {
    pub id: String,
    pub external_id: String,
    pub title: String,
    pub client: String,
    pub project: Option<String>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub msg_count: Option<i64>,
}

impl From<ConversationRow> for ConversationItem {
    fn from(r: ConversationRow) -> Self {
        Self {
            id: r.id.hyphenated().to_string(),
            external_id: r.external_id,
            title: r.title,
            client: r.client,
            project: r.project,
            started_at: r.started_at,
            ended_at: r.ended_at,
            msg_count: r.msg_count,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ConversationDetail {
    #[serde(flatten)]
    pub item: ConversationItem,
    pub transcript: ParsedTranscript,
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::Uri;

    const ID: &str = "0190f3a2000070008000000000000001";

    fn node_params(
        after: Option<String>,
        before: Option<String>,
        sort: NodeSortName,
    ) -> NodeListParams {
        NodeListParams {
            node_type: None,
            sort: Some(sort),
            after,
            before,
        }
    }

    #[test]
    fn cursor_roundtrip_each_sort() {
        let id = Uuid::try_parse(ID).unwrap();
        let by_name = encode(1_783_242_000_250, id, Some("zoë.al.der"));
        let p = node_params(Some(by_name.clone()), None, NodeSortName::Name);
        let (_, _, at) = p.check().unwrap();
        let PageAt::After(key) = at else {
            panic!("after")
        };
        assert_eq!(key.text.as_deref(), Some("zoë.al.der"));
        assert_eq!(encode(key.ms, key.id, key.text.as_deref()), by_name);
        let plain = encode(-5, id, None);
        assert!(
            node_params(None, Some(plain.clone()), NodeSortName::Newest)
                .check()
                .is_ok()
        );
        let doc = DocListParams {
            kind: None,
            author: None,
            from: None,
            to: None,
            sort: None,
            after: Some(encode(1, id, Some("2026-03"))),
            before: None,
        };
        assert!(doc.check().is_ok());
        let conv = ConversationListParams {
            after: None,
            before: Some(plain),
        };
        assert!(matches!(conv.check().unwrap(), PageAt::Before(_)));
    }

    #[test]
    fn cursor_rejected() {
        let by = |c: &str, s| node_params(Some(c.to_owned()), None, s).check().is_err();
        assert!(by(&format!("1.{}.x", &ID[..31]), NodeSortName::Name));
        assert!(by(&format!("1.{ID}0.x"), NodeSortName::Name));
        assert!(by(&format!("abc.{ID}.x"), NodeSortName::Name));
        assert!(by(&format!("1.{ID}.x"), NodeSortName::Newest));
        assert!(by(&format!("1.{ID}"), NodeSortName::Name));
        assert!(by(&format!("1.{ID}.a\u{7}b"), NodeSortName::Name));
        assert!(by(
            &format!("1.{ID}.{}", "x".repeat(1_025)),
            NodeSortName::Name
        ));
        assert!(by(&format!("1.{ID}."), NodeSortName::Name));
    }

    #[test]
    fn after_and_before_rejected() {
        let c = format!("1.{ID}");
        let p = node_params(Some(c.clone()), Some(c), NodeSortName::Newest);
        assert!(p.check().is_err());
    }

    #[test]
    fn unknown_and_repeated_keys_rejected() {
        let nodes = |q: &str| {
            let uri: Uri = format!("/api/library/nodes?{q}").parse().unwrap();
            Query::<NodeListParams>::try_from_uri(&uri).map(|q| q.0)
        };
        assert!(nodes("type=Place&sort=newest").is_ok());
        assert!(nodes("extra=1").is_err());
        assert!(nodes("sort=newest&sort=oldest").is_err());
        assert!(nodes("sort=Newest").is_err());
        assert!(nodes("type=place").is_err());
        let docs = |q: &str| {
            let uri: Uri = format!("/api/library/documents?{q}").parse().unwrap();
            Query::<DocListParams>::try_from_uri(&uri).map(|q| q.0)
        };
        assert!(docs("kind=journal&author=user").is_ok());
        assert!(docs("kind=journal&kind=analysis").is_err());
        assert!(docs("q=x").is_err());
    }

    #[test]
    fn doc_dates_checked() {
        let doc = |from: Option<&str>, to: Option<&str>| DocListParams {
            kind: None,
            author: None,
            from: from.map(str::to_owned),
            to: to.map(str::to_owned),
            sort: None,
            after: None,
            before: None,
        };
        assert!(doc(Some("2026-13-01"), None).check().is_err());
        assert!(doc(Some("2026-3-1"), None).check().is_err());
        assert!(doc(Some("2026-03-02"), Some("2026-03-01")).check().is_err());
        assert!(doc(Some("2026-03-01"), Some("2026-03-01")).check().is_ok());
    }
}
