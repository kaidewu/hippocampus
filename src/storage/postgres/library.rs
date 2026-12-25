use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::{doc_ref, node_ref, parse_col, uuid_col};
use crate::domain::{Author, LangTag};
use crate::storage::{
    ConversationRow, DateSort, DocListFilter, DocListRow, ListRows, NodeListFilter, NodeListRow,
    NodeSort, PageAt, StorageError, SuggestRow,
};

// ponytail: full scan plus sort is sub-millisecond at today's sizes; past ~50k documents add an
// expression index on the label tuple, one migration per engine kept in step.

macro_rules! label {
    () => {
        "(COALESCE(occurred_at, to_char(to_timestamp(created_at / 1000.0) AT TIME ZONE 'UTC', 'YYYY-MM-DD')) COLLATE \"C\")"
    };
}

macro_rules! nodes_name {
    ($cmp:literal, $ord:literal) => {
        concat!(
            "SELECT id, handle, type, name, summary, name_norm, created_at FROM nodes \
             WHERE deleted_at IS NULL AND ($1 IS NULL OR type = $1) \
             AND ($3 IS NULL OR (name_norm, created_at, id) ",
            $cmp,
            " ($2, $3, $4)) \
             ORDER BY name_norm ",
            $ord,
            ", created_at ",
            $ord,
            ", id ",
            $ord,
            " LIMIT $5"
        )
    };
}

macro_rules! nodes_time {
    ($cmp:literal, $ord:literal) => {
        concat!(
            "SELECT id, handle, type, name, summary, name_norm, created_at FROM nodes \
             WHERE deleted_at IS NULL AND ($1 IS NULL OR type = $1) \
             AND ($2 IS NULL OR (created_at, id) ",
            $cmp,
            " ($2, $3)) \
             ORDER BY created_at ",
            $ord,
            ", id ",
            $ord,
            " LIMIT $4"
        )
    };
}

macro_rules! docs {
    ($cmp:literal, $ord:literal) => {
        concat!(
            "SELECT id, handle, kind, author, client, lang, created_at, ",
            label!(),
            " AS date_label, substr(text, 1, 400) AS head FROM documents \
             WHERE deleted_at IS NULL AND ($1 IS NULL OR kind = $1) AND ($2 IS NULL OR author = $2) \
             AND ($3 IS NULL OR ",
            label!(),
            " || '~' >= $3) AND ($4 IS NULL OR ",
            label!(),
            " <= $4) \
             AND ($6 IS NULL OR (",
            label!(),
            ", created_at, id) ",
            $cmp,
            " ($5, $6, $7)) \
             AND ($9 IS NULL OR id IN (SELECT document_id FROM node_documents \
             WHERE node_id = $9 AND deleted_at IS NULL)) ORDER BY ",
            label!(),
            " ",
            $ord,
            ", created_at ",
            $ord,
            ", id ",
            $ord,
            " LIMIT $8"
        )
    };
}

macro_rules! convs {
    ($cmp:literal, $ord:literal) => {
        concat!(
            "SELECT id, client, external_id, title, project, started_at, ended_at, msg_count, \
             COALESCE(started_at, created_at) AS sort_ms FROM conversations \
             WHERE ($1 IS NULL OR (COALESCE(started_at, created_at), id) ",
            $cmp,
            " ($1, $2)) ORDER BY COALESCE(started_at, created_at) ",
            $ord,
            ", id ",
            $ord,
            " LIMIT $3"
        )
    };
}

const NODES_COUNT: &str =
    "SELECT count(*) FROM nodes WHERE deleted_at IS NULL AND ($1 IS NULL OR type = $1)";
const DOCS_COUNT: &str = concat!(
    "SELECT count(*) FROM documents WHERE deleted_at IS NULL \
     AND ($1 IS NULL OR kind = $1) AND ($2 IS NULL OR author = $2) \
     AND ($3 IS NULL OR ",
    label!(),
    " || '~' >= $3) AND ($4 IS NULL OR ",
    label!(),
    " <= $4) \
     AND ($5 IS NULL OR id IN (SELECT document_id FROM node_documents \
     WHERE node_id = $5 AND deleted_at IS NULL))"
);
const CONVS_COUNT: &str = "SELECT count(*) FROM conversations";
const CONV_DETAIL: &str = "SELECT id, client, external_id, title, project, started_at, ended_at, \
     msg_count, COALESCE(started_at, created_at) AS sort_ms, text FROM conversations WHERE id = $1";

const SUGGEST: &str = "WITH hits AS ( \
       SELECT id AS node_id, name_norm AS norm, NULL::text AS alias, 0 AS via FROM nodes \
       WHERE deleted_at IS NULL AND strpos(name_norm, $1) > 0 \
       UNION ALL \
       SELECT a.node_id, a.alias_norm, a.alias, 1 FROM node_aliases a JOIN nodes n ON n.id = a.node_id \
       WHERE n.deleted_at IS NULL AND strpos(a.alias_norm, $1) > 0), \
     ranked AS (SELECT node_id, alias, norm, via + CASE WHEN norm = $1 THEN 0 \
       WHEN strpos(norm, $1) = 1 THEN 2 WHEN strpos(norm, ' ' || $1) > 0 THEN 4 ELSE 6 END AS rank \
       FROM hits), \
     best AS (SELECT node_id, alias, rank, \
       row_number() OVER (PARTITION BY node_id ORDER BY rank, norm) AS n FROM ranked) \
     SELECT n.id, n.handle, n.type, n.name, b.alias FROM best b JOIN nodes n ON n.id = b.node_id \
     WHERE b.n = 1 ORDER BY b.rank, n.name_norm, n.created_at, n.id LIMIT $2";

fn conversation_row(row: &sqlx::postgres::PgRow) -> Result<ConversationRow, StorageError> {
    Ok(ConversationRow {
        id: uuid_col(row, "id")?,
        client: row.try_get("client")?,
        external_id: row.try_get("external_id")?,
        title: row.try_get("title")?,
        project: row.try_get("project")?,
        started_at: row.try_get("started_at")?,
        ended_at: row.try_get("ended_at")?,
        msg_count: row.try_get("msg_count")?,
        sort_ms: row.try_get("sort_ms")?,
    })
}

pub(super) async fn nodes(
    pool: &PgPool,
    f: &NodeListFilter,
    sort: NodeSort,
    at: &PageAt,
    limit: u32,
) -> Result<ListRows<NodeListRow>, StorageError> {
    let (before, key) = at.parts();
    let ty = f.node_type.map(|t| t.as_str());
    let (ms, id) = (key.map(|k| k.ms), key.map(|k| k.id));
    let query = match sort {
        NodeSort::Name if before => sqlx::query(nodes_name!("<", "DESC")),
        NodeSort::Name => sqlx::query(nodes_name!(">", "ASC")),
        _ if (sort == NodeSort::Newest) != before => sqlx::query(nodes_time!("<", "DESC")),
        _ => sqlx::query(nodes_time!(">", "ASC")),
    }
    .bind(ty);
    let query = if sort == NodeSort::Name {
        query.bind(key.and_then(|k| k.text.as_deref()))
    } else {
        query
    };
    let rows = query
        .bind(ms)
        .bind(id)
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?;
    let total: i64 = sqlx::query_scalar(NODES_COUNT)
        .bind(ty)
        .fetch_one(pool)
        .await?;
    let rows = rows
        .iter()
        .map(|r| {
            Ok(NodeListRow {
                node: node_ref(r)?,
                summary: r.try_get("summary")?,
                name_norm: r.try_get("name_norm")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    Ok(ListRows {
        rows,
        total: total as u64,
    })
}

// ponytail: one scan of names and aliases per lookup; a trigram index per engine if it gets slow.
pub(super) async fn suggest(
    pool: &PgPool,
    folded: &str,
    limit: u32,
) -> Result<Vec<SuggestRow>, StorageError> {
    let rows = sqlx::query(SUGGEST)
        .bind(folded)
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?;
    rows.iter()
        .map(|r| {
            Ok(SuggestRow {
                node: node_ref(r)?,
                alias: r.try_get("alias")?,
            })
        })
        .collect()
}

pub(super) async fn documents(
    pool: &PgPool,
    f: &DocListFilter,
    sort: DateSort,
    at: &PageAt,
    limit: u32,
) -> Result<ListRows<DocListRow>, StorageError> {
    let (before, key) = at.parts();
    let kind = f.kind.map(|k| k.as_str());
    let author = f.author.map(|a| a.as_str());
    let desc = (sort == DateSort::Newest) != before;
    let sql = if desc {
        docs!("<", "DESC")
    } else {
        docs!(">", "ASC")
    };
    let rows = sqlx::query(sql)
        .bind(kind)
        .bind(author)
        .bind(&f.from)
        .bind(&f.to)
        .bind(key.and_then(|k| k.text.as_deref()))
        .bind(key.map(|k| k.ms))
        .bind(key.map(|k| k.id))
        .bind(i64::from(limit))
        .bind(f.node)
        .fetch_all(pool)
        .await?;
    let total: i64 = sqlx::query_scalar(DOCS_COUNT)
        .bind(kind)
        .bind(author)
        .bind(&f.from)
        .bind(&f.to)
        .bind(f.node)
        .fetch_one(pool)
        .await?;
    let rows = rows
        .iter()
        .map(|r| {
            Ok(DocListRow {
                doc: doc_ref(r)?,
                author: parse_col::<Author>(r, "author", "unknown author")?,
                client: r.try_get("client")?,
                lang: LangTag::new(&r.try_get::<String, _>("lang")?)
                    .map_err(|_| StorageError::Corrupt("bad lang tag"))?,
                head: r.try_get("head")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    Ok(ListRows {
        rows,
        total: total as u64,
    })
}

pub(super) async fn conversations(
    pool: &PgPool,
    at: &PageAt,
    limit: u32,
) -> Result<ListRows<ConversationRow>, StorageError> {
    let (before, key) = at.parts();
    let sql = if before {
        convs!(">", "ASC")
    } else {
        convs!("<", "DESC")
    };
    let rows = sqlx::query(sql)
        .bind(key.map(|k| k.ms))
        .bind(key.map(|k| k.id))
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?;
    let total: i64 = sqlx::query_scalar(CONVS_COUNT).fetch_one(pool).await?;
    Ok(ListRows {
        rows: rows
            .iter()
            .map(conversation_row)
            .collect::<Result<_, _>>()?,
        total: total as u64,
    })
}

pub(super) async fn conversation(
    pool: &PgPool,
    id: Uuid,
) -> Result<Option<(ConversationRow, String)>, StorageError> {
    let row = sqlx::query(CONV_DETAIL)
        .bind(id)
        .fetch_optional(pool)
        .await?;
    row.map(|r| Ok((conversation_row(&r)?, r.try_get("text")?)))
        .transpose()
}
