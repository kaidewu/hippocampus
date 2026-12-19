use sqlx::SqlitePool;

use super::apply::logged;
use crate::storage::{ActivityFacetRows, ActivityFilter, LoggedChange, StorageError};

macro_rules! activity_sql {
    () => {
        "\
SELECT seq, change_id, device_id, hlc, entity, entity_id, op, payload FROM changes \
WHERE hlc >= ?1 AND (hlc, seq) < (?2, ?3) \
  AND (?4 IS NULL OR entity = ?4) AND (?5 IS NULL OR op = ?5) AND (?6 IS NULL OR device_id = ?6) \
  AND (?7 IS NULL OR (entity IN ('document', 'persona', 'conversation') \
       AND json_extract(payload, '$.client') = ?7)) \
ORDER BY hlc DESC, seq DESC LIMIT ?8"
    };
}

const ACTIVITY: &str = activity_sql!();

const DEVICES: &str = "\
SELECT d.device_id, (SELECT t.name FROM device_tokens t WHERE t.device_id = d.device_id \
    ORDER BY (t.revoked_at IS NULL) DESC, t.created_at DESC LIMIT 1) AS name \
FROM (SELECT DISTINCT device_id FROM changes) d ORDER BY d.device_id";

const CLIENTS: &str = "SELECT client FROM documents UNION SELECT client FROM conversations \
     ORDER BY client";

pub(super) async fn activity(
    pool: &SqlitePool,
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
        .bind(limit)
        .fetch_all(pool)
        .await?
        .iter()
        .map(logged)
        .collect()
}

pub(super) async fn activity_facets(pool: &SqlitePool) -> Result<ActivityFacetRows, StorageError> {
    Ok(ActivityFacetRows {
        devices: sqlx::query_as(DEVICES).fetch_all(pool).await?,
        clients: sqlx::query_scalar(CLIENTS).fetch_all(pool).await?,
    })
}

#[cfg(test)]
mod tests {
    use sqlx::Row;
    use sqlx::sqlite::SqlitePoolOptions;

    #[tokio::test]
    async fn activity_plan_seeks_index() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("src/storage/sqlite/migrations")
            .run(&pool)
            .await
            .unwrap();
        let rows = sqlx::query(concat!("EXPLAIN QUERY PLAN ", activity_sql!()))
            .bind("0000000000000.00000")
            .bind("9999999999999.65535")
            .bind(i64::MAX)
            .bind(None::<String>)
            .bind(None::<String>)
            .bind(None::<String>)
            .bind(None::<String>)
            .bind(51)
            .fetch_all(&pool)
            .await
            .unwrap();
        let plan: Vec<String> = rows.iter().map(|r| r.get("detail")).collect();
        let plan = plan.join("\n");
        assert!(
            plan.contains("SEARCH changes USING INDEX changes_hlc (hlc>? AND hlc<?)"),
            "{plan}"
        );
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }
}
