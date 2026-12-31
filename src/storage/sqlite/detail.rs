use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use super::apply::logged;
use super::document_row;
use crate::domain::LangTag;
use crate::storage::{
    HistoryKey, LoggedChange, NodeHistoryRows, OriginalText, RelationRow, StorageError,
};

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

const STATEMENTS: &str = "\
WITH grp(id) AS (SELECT ?1 UNION SELECT loser_id FROM node_redirects WHERE survivor_id = ?1) \
SELECT seq, change_id, device_id, hlc, entity, entity_id, op, payload FROM changes \
WHERE entity = 'node' AND op = 'update' AND entity_id IN (SELECT id FROM grp) \
  AND payload <> 'null' AND json_extract(payload, '$.set.status') IS NOT NULL";

// One statement: with separate reads, a forget in between would turn "forgotten" into "none".
// The stamp names the winning create change, which after a merge carries another edge id.
const RELATION: &str = "\
SELECT e.note, e.created_at AS edge_created_at, d.id, d.handle, d.kind, d.author, d.client, \
  d.lang, d.text, d.text_hash, d.occurred_at, d.created_at, \
  COALESCE(d.occurred_at, strftime('%Y-%m-%d', d.created_at / 1000, 'unixepoch')) AS date_label, \
  (e.source_doc_id IS NOT NULL OR EXISTS ( \
    SELECT 1 FROM stamps s \
    JOIN changes c ON c.hlc = s.hlc AND c.device_id = s.device_id \
      AND c.entity = 'edge' AND c.op = 'create' \
    JOIN tombstones t ON t.entity_id = unhex(replace(json_extract(c.payload, '$.source_doc_id'), '-', '')) \
    WHERE s.key = e.id AND s.field = 'create')) AS had_source \
FROM edges e LEFT JOIN documents d ON d.id = e.source_doc_id AND d.deleted_at IS NULL \
WHERE e.id = ?1 AND e.deleted_at IS NULL";

const LOSERS: &str = "SELECT loser_id FROM node_redirects WHERE survivor_id = ?1";
const ORIGINAL: &str = "SELECT lang, text FROM originals \
     WHERE entity_id = ?1 AND entity = 'document' AND field = 'text'";

pub(super) async fn thread_statements(
    pool: &SqlitePool,
    node: Uuid,
) -> Result<Vec<LoggedChange>, StorageError> {
    let rows = sqlx::query(STATEMENTS).bind(node).fetch_all(pool).await?;
    rows.iter().map(logged).collect()
}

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

pub(super) async fn relation(
    pool: &SqlitePool,
    edge: Uuid,
) -> Result<Option<RelationRow>, StorageError> {
    let Some(row) = sqlx::query(RELATION)
        .bind(edge)
        .fetch_optional(pool)
        .await?
    else {
        return Ok(None);
    };
    let source = match row.try_get::<Option<Uuid>, _>("id")? {
        Some(_) => Some(document_row(&row)?),
        None => None,
    };
    Ok(Some(RelationRow {
        note: row.try_get("note")?,
        recorded_at: row.try_get("edge_created_at")?,
        source,
        had_source: row.try_get("had_source")?,
    }))
}
