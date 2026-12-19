use sqlx::PgPool;

use super::apply::logged;
use crate::storage::{ActivityFacetRows, ActivityFilter, LoggedChange, StorageError};

const ACTIVITY: &str = "\
SELECT seq, change_id, device_id, hlc, entity, entity_id, op, payload FROM changes \
WHERE hlc >= $1 AND (hlc, seq) < ($2, $3) \
  AND ($4::text IS NULL OR entity = $4) AND ($5::text IS NULL OR op = $5) \
  AND ($6::text IS NULL OR device_id = $6) \
  AND ($7::text IS NULL OR (entity IN ('document', 'persona', 'conversation') \
       AND (payload::jsonb ->> 'client') = $7)) \
ORDER BY hlc DESC, seq DESC LIMIT $8";

const DEVICES: &str = "\
SELECT d.device_id, (SELECT t.name FROM device_tokens t WHERE t.device_id = d.device_id \
    ORDER BY (t.revoked_at IS NULL) DESC, t.created_at DESC LIMIT 1) AS name \
FROM (SELECT DISTINCT device_id FROM changes) d ORDER BY d.device_id";

const CLIENTS: &str = "SELECT client FROM documents UNION SELECT client FROM conversations \
     ORDER BY client";

pub(super) async fn activity(
    pool: &PgPool,
    f: &ActivityFilter,
    limit: u32,
) -> Result<Vec<LoggedChange>, StorageError> {
    sqlx::query(ACTIVITY)
        .bind(f.from.encode())
        .bind(f.below.hlc.encode())
        .bind(f.below.seq)
        .bind(&f.entity)
        .bind(&f.op)
        .bind(&f.device)
        .bind(&f.client)
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?
        .iter()
        .map(logged)
        .collect()
}

pub(super) async fn activity_facets(pool: &PgPool) -> Result<ActivityFacetRows, StorageError> {
    Ok(ActivityFacetRows {
        devices: sqlx::query_as(DEVICES).fetch_all(pool).await?,
        clients: sqlx::query_scalar(CLIENTS).fetch_all(pool).await?,
    })
}
