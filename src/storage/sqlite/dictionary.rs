use sqlx::{Row, SqlitePool};

use super::node_ref;
use crate::storage::{DictionaryRow, ListRows, NodeListRow, PageAt, StorageError};

macro_rules! filter {
    () => {
        "FROM nodes n WHERE deleted_at IS NULL \
         AND (type = 'Term' OR EXISTS (SELECT 1 FROM node_aliases a WHERE a.node_id = n.id)) \
         AND (?1 IS NULL OR instr(name_norm, ?1) > 0 \
         OR EXISTS (SELECT 1 FROM node_aliases a WHERE a.node_id = n.id \
         AND instr(a.alias_norm, ?1) > 0))"
    };
}

macro_rules! entries {
    ($cmp:literal, $ord:literal) => {
        concat!(
            "SELECT id, handle, type, name, summary, name_norm, created_at ",
            filter!(),
            " AND (?3 IS NULL OR (name_norm, created_at, id) ",
            $cmp,
            " (?2, ?3, ?4)) ORDER BY name_norm ",
            $ord,
            ", created_at ",
            $ord,
            ", id ",
            $ord,
            " LIMIT ?5"
        )
    };
}

const COUNT: &str = concat!("SELECT count(*) ", filter!());
const ALIASES: &str = "SELECT alias FROM node_aliases WHERE node_id = ?1 ORDER BY alias_norm";

// ponytail: one scan of names and aliases per page; a trigram index per engine if it gets slow.
pub(super) async fn list(
    pool: &SqlitePool,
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
        .bind(limit)
        .fetch_all(pool)
        .await?;
    let total: i64 = sqlx::query_scalar(COUNT)
        .bind(folded)
        .fetch_one(pool)
        .await?;
    let mut rows = Vec::with_capacity(found.len());
    for r in &found {
        let entry = NodeListRow {
            node: node_ref(r)?,
            summary: r.try_get("summary")?,
            name_norm: r.try_get("name_norm")?,
            created_at: r.try_get("created_at")?,
        };
        let aliases = sqlx::query_scalar(ALIASES)
            .bind(entry.node.id)
            .fetch_all(pool)
            .await?;
        rows.push(DictionaryRow { entry, aliases });
    }
    Ok(ListRows {
        rows,
        total: total as u64,
    })
}
