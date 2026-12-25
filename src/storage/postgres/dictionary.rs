use std::collections::HashMap;

use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::{node_ref, uuid_col};
use crate::storage::{DictionaryRow, ListRows, NodeListRow, PageAt, StorageError};

macro_rules! filter {
    () => {
        "FROM nodes n WHERE deleted_at IS NULL \
         AND (type = 'Term' OR EXISTS (SELECT 1 FROM node_aliases a WHERE a.node_id = n.id)) \
         AND ($1::text IS NULL OR strpos(name_norm, $1) > 0 \
         OR EXISTS (SELECT 1 FROM node_aliases a WHERE a.node_id = n.id \
         AND strpos(a.alias_norm, $1) > 0))"
    };
}

macro_rules! entries {
    ($cmp:literal, $ord:literal) => {
        concat!(
            "SELECT id, handle, type, name, summary, name_norm, created_at ",
            filter!(),
            " AND ($3::bigint IS NULL OR (name_norm, created_at, id) ",
            $cmp,
            " ($2, $3, $4)) ORDER BY name_norm ",
            $ord,
            ", created_at ",
            $ord,
            ", id ",
            $ord,
            " LIMIT $5"
        )
    };
}

const COUNT: &str = concat!("SELECT count(*) ", filter!());
const ALIASES: &str =
    "SELECT node_id, alias FROM node_aliases WHERE node_id = ANY($1) ORDER BY alias_norm";

// ponytail: one scan of names and aliases per page; a trigram index per engine if it gets slow.
pub(super) async fn list(
    pool: &PgPool,
    folded: Option<&str>,
    at: &PageAt,
    limit: u32,
) -> Result<ListRows<DictionaryRow>, StorageError> {
    let (before, key) = at.parts();
    let sql = if before {
        entries!("<", "DESC")
    } else {
        entries!(">", "ASC")
    };
    let found = sqlx::query(sql)
        .bind(folded)
        .bind(key.and_then(|k| k.text.as_deref()))
        .bind(key.map(|k| k.ms))
        .bind(key.map(|k| k.id))
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?;
    let total: i64 = sqlx::query_scalar(COUNT)
        .bind(folded)
        .fetch_one(pool)
        .await?;
    let mut rows = found
        .iter()
        .map(|r| {
            Ok(DictionaryRow {
                entry: NodeListRow {
                    node: node_ref(r)?,
                    summary: r.try_get("summary")?,
                    name_norm: r.try_get("name_norm")?,
                    created_at: r.try_get("created_at")?,
                },
                aliases: Vec::new(),
            })
        })
        .collect::<Result<Vec<_>, StorageError>>()?;
    let ids: Vec<Uuid> = rows.iter().map(|r| r.entry.node.id).collect();
    let mut aliases: HashMap<Uuid, Vec<String>> = HashMap::new();
    for r in sqlx::query(ALIASES).bind(&ids).fetch_all(pool).await? {
        aliases
            .entry(uuid_col(&r, "node_id")?)
            .or_default()
            .push(r.try_get("alias")?);
    }
    for row in &mut rows {
        row.aliases = aliases.remove(&row.entry.node.id).unwrap_or_default();
    }
    Ok(ListRows {
        rows,
        total: total as u64,
    })
}
