use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use super::apply::logged;
use crate::domain::LangTag;
use crate::storage::{HistoryKey, NodeHistoryRows, OriginalText, StorageError};

// ponytail: the edge leg scans every edge/create row and parses its JSON per request; add a
// (entity, op) partial index per engine if history gets slow.
const HISTORY: &str = "\
WITH grp(id) AS (SELECT ?1 UNION SELECT loser_id FROM node_redirects WHERE survivor_id = ?1), \
keys(id) AS (SELECT id FROM grp UNION SELECT c.entity_id FROM changes c \
  WHERE c.entity = 'edge' AND c.op = 'create' AND c.payload <> 'null' \
  AND (unhex(replace(json_extract(c.payload, '$.src_id'), '-', '')) IN (SELECT id FROM grp) \
    OR unhex(replace(json_extract(c.payload, '$.dst_id'), '-', '')) IN (SELECT id FROM grp)) \
  UNION SELECT id FROM edges WHERE src_id IN (SELECT id FROM grp) OR dst_id IN (SELECT id FROM grp)) \
SELECT seq, change_id, device_id, hlc, entity, entity_id, op, payload FROM changes \
WHERE entity_id IN (SELECT id FROM keys) AND payload <> 'null' AND op <> 'redact' \
  AND (?2 IS NULL OR (hlc, seq) < (?2, ?3)) \
ORDER BY hlc DESC, seq DESC LIMIT ?4";

const LOSERS: &str = "SELECT loser_id FROM node_redirects WHERE survivor_id = ?1";
const ORIGINAL: &str = "SELECT lang, text FROM originals \
     WHERE entity_id = ?1 AND entity = 'document' AND field = 'text'";

pub(super) async fn node_history(
    pool: &SqlitePool,
    node: Uuid,
    before: Option<&HistoryKey>,
    limit: u32,
) -> Result<NodeHistoryRows, StorageError> {
    let rows = sqlx::query(HISTORY)
        .bind(node)
        .bind(before.map(|k| k.hlc.encode()))
        .bind(before.map(|k| k.seq))
        .bind(limit)
        .fetch_all(pool)
        .await?;
    let changes = rows.iter().map(logged).collect::<Result<_, _>>()?;
    let mut group = vec![node];
    group.extend(
        sqlx::query_scalar::<_, Uuid>(LOSERS)
            .bind(node)
            .fetch_all(pool)
            .await?,
    );
    Ok(NodeHistoryRows { group, changes })
}

pub(super) async fn document_original(
    pool: &SqlitePool,
    id: Uuid,
) -> Result<Option<OriginalText>, StorageError> {
    let Some(row) = sqlx::query(ORIGINAL).bind(id).fetch_optional(pool).await? else {
        return Ok(None);
    };
    Ok(Some(OriginalText {
        lang: LangTag::new(&row.try_get::<String, _>("lang")?)
            .map_err(|_| StorageError::Corrupt("bad lang tag"))?,
        text: row.try_get("text")?,
    }))
}
