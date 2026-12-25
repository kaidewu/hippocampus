use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::{node_ref, parse_col, uuid_col};
use crate::domain::{Author, DocKind, LangTag};
use crate::storage::{ListRows, NodeRef, PageAt, PeriodRow, StorageError, TimelineRow};

/// The only definition of a dated memory: its month, its bare year, or `undated`.
macro_rules! period {
    () => {
        "(CASE WHEN occurred_at ~ '^[0-9]{4}$' THEN occurred_at \
         WHEN occurred_at ~ '^[0-9]{4}-(0[1-9]|1[0-2])(-[0-9]{2})?$' THEN left(occurred_at, 7) \
         ELSE 'undated' END) COLLATE \"C\""
    };
}

// Live documents with a live link to every id in the array; NULL means all.
macro_rules! scope {
    ($ids:literal) => {
        concat!(
            "documents.deleted_at IS NULL AND (",
            $ids,
            "::uuid[] IS NULL OR (SELECT count(*) FROM node_documents nd \
             WHERE nd.document_id = documents.id AND nd.deleted_at IS NULL \
             AND nd.node_id = ANY(",
            $ids,
            ")) = cardinality(",
            $ids,
            "))"
        )
    };
}

macro_rules! key {
    () => {
        "((CASE WHEN $1 = 'undated' THEN '' ELSE occurred_at END) COLLATE \"C\")"
    };
}

macro_rules! memories {
    ($cmp:literal, $ord:literal) => {
        concat!(
            "SELECT id, handle, kind, author, client, lang, occurred_at, created_at, \
             substr(text, 1, 400) AS head FROM documents WHERE ",
            scope!("$2"),
            " AND ",
            period!(),
            " = $1 AND ($4 IS NULL OR (",
            key!(),
            ", created_at, id) ",
            $cmp,
            " ($3, $4, $5)) ORDER BY ",
            key!(),
            " ",
            $ord,
            ", created_at ",
            $ord,
            ", id ",
            $ord,
            " LIMIT $6"
        )
    };
}

// ponytail: every read scans the documents, as the Index does; past ~50k documents add an
// expression index on the period, one migration per engine kept in step.
const YEARS: &str = concat!(
    "SELECT CASE WHEN p = 'undated' THEN p ELSE left(p, 4) END AS period, count(*) AS total \
     FROM (SELECT ",
    period!(),
    " AS p FROM documents WHERE ",
    scope!("$1"),
    ") AS d GROUP BY 1"
);
const MONTHS: &str = concat!(
    "SELECT p AS period, count(*) AS total FROM (SELECT ",
    period!(),
    " AS p FROM documents WHERE ",
    scope!("$1"),
    ") AS d WHERE left(p, 4) = $2 GROUP BY 1"
);
const COUNT: &str = concat!(
    "SELECT count(*) FROM documents WHERE ",
    scope!("$2"),
    " AND ",
    period!(),
    " = $1"
);
const CHOICES: &str = "SELECT id, handle, type, name FROM nodes n \
     WHERE n.deleted_at IS NULL AND n.type IN ('Person', 'Place', 'Emotion', 'Theme') \
     AND EXISTS (SELECT 1 FROM node_documents nd JOIN documents d ON d.id = nd.document_id \
     WHERE nd.node_id = n.id AND nd.deleted_at IS NULL AND d.deleted_at IS NULL \
     AND ($1 IS NULL OR d.id IN (SELECT document_id FROM node_documents \
     WHERE node_id = $1 AND deleted_at IS NULL))) ORDER BY n.name_norm, n.created_at, n.id";

fn id_list(nodes: &[Uuid]) -> Option<&[Uuid]> {
    (!nodes.is_empty()).then_some(nodes)
}

pub(super) async fn periods(
    pool: &PgPool,
    year: Option<&str>,
    nodes: &[Uuid],
) -> Result<Vec<PeriodRow>, StorageError> {
    let query = sqlx::query(if year.is_some() { MONTHS } else { YEARS }).bind(id_list(nodes));
    let query = match year {
        Some(year) => query.bind(year),
        None => query,
    };
    query
        .fetch_all(pool)
        .await?
        .iter()
        .map(|r| {
            Ok(PeriodRow {
                period: r.try_get("period")?,
                total: r.try_get::<i64, _>("total")? as u64,
            })
        })
        .collect()
}

pub(super) async fn memories(
    pool: &PgPool,
    period: &str,
    nodes: &[Uuid],
    at: &PageAt,
    limit: u32,
) -> Result<ListRows<TimelineRow>, StorageError> {
    let (before, key) = at.parts();
    let sql = if before {
        memories!(">", "ASC")
    } else {
        memories!("<", "DESC")
    };
    let ids = id_list(nodes);
    let rows = sqlx::query(sql)
        .bind(period)
        .bind(ids)
        // Undated cursors carry no text: a NULL here would drop every row.
        .bind(key.map(|k| k.text.as_deref().unwrap_or_default()))
        .bind(key.map(|k| k.ms))
        .bind(key.map(|k| k.id))
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?;
    let total: i64 = sqlx::query_scalar(COUNT)
        .bind(period)
        .bind(ids)
        .fetch_one(pool)
        .await?;
    let rows = rows
        .iter()
        .map(|r| {
            Ok(TimelineRow {
                id: uuid_col(r, "id")?,
                handle_key: r.try_get("handle")?,
                kind: parse_col::<DocKind>(r, "kind", "unknown document kind")?,
                author: parse_col::<Author>(r, "author", "unknown author")?,
                client: r.try_get("client")?,
                lang: LangTag::new(&r.try_get::<String, _>("lang")?)
                    .map_err(|_| StorageError::Corrupt("bad lang tag"))?,
                head: r.try_get("head")?,
                occurred_at: r.try_get("occurred_at")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    Ok(ListRows {
        rows,
        total: total as u64,
    })
}

pub(super) async fn choices(
    pool: &PgPool,
    node: Option<Uuid>,
) -> Result<Vec<NodeRef>, StorageError> {
    let rows = sqlx::query(CHOICES).bind(node).fetch_all(pool).await?;
    rows.iter().map(node_ref).collect()
}
