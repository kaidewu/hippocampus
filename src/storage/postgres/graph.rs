use sqlx::{PgPool, Row};

use super::{begin_snapshot, node_ref, uuid_col};
use crate::storage::{GraphEdgeRow, GraphNodeRow, GraphRows, StorageError};

const NODES: &str = "SELECT id, handle, type, name, prev_handle, next_handle FROM (\
     SELECT id, handle, type, name, deleted_at, \
     lag(handle) OVER (ORDER BY handle) AS prev_handle, \
     lead(handle) OVER (ORDER BY handle) AS next_handle \
     FROM nodes) t WHERE deleted_at IS NULL ORDER BY handle";

const EDGES: &str = "SELECT e.src_id, e.dst_id, e.type AS edge_type FROM edges e \
     JOIN nodes s ON s.id = e.src_id JOIN nodes d ON d.id = e.dst_id \
     WHERE e.deleted_at IS NULL AND s.deleted_at IS NULL AND d.deleted_at IS NULL \
     AND e.src_id <> e.dst_id";

pub(super) async fn graph_rows(pool: &PgPool) -> Result<GraphRows, StorageError> {
    let mut tx = begin_snapshot(pool).await?;
    let nodes = sqlx::query(NODES)
        .fetch_all(&mut *tx)
        .await?
        .iter()
        .map(|r| {
            Ok(GraphNodeRow {
                node: node_ref(r)?,
                prev_handle: r.try_get("prev_handle")?,
                next_handle: r.try_get("next_handle")?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    let edges = sqlx::query(EDGES)
        .fetch_all(&mut *tx)
        .await?
        .iter()
        .map(|r| {
            Ok(GraphEdgeRow {
                src: uuid_col(r, "src_id")?,
                dst: uuid_col(r, "dst_id")?,
                edge_type: r.try_get("edge_type")?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    tx.commit().await?;
    Ok(GraphRows { nodes, edges })
}
