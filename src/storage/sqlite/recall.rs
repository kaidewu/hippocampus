use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use super::{doc_ref, node_ref, parse_col, uuid_col};
use crate::domain::{Author, LangTag};
use crate::storage::{DocLink, EdgePair, NormRow, SnapshotDoc, SnapshotRows, StorageError};

pub(super) fn fts5_match(terms: &[String]) -> String {
    terms
        .iter()
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" OR ")
}

async fn ranked_ids(
    pool: &SqlitePool,
    sql: &'static str,
    terms: &[String],
    limit: u32,
) -> Result<Vec<Uuid>, StorageError> {
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(sql)
        .bind(fts5_match(terms))
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?;
    rows.iter().map(|r| uuid_col(r, "id")).collect()
}

pub(super) async fn fts_nodes(
    pool: &SqlitePool,
    terms: &[String],
    limit: u32,
) -> Result<Vec<Uuid>, StorageError> {
    ranked_ids(
        pool,
        "SELECT h.node_id AS id FROM (SELECT node_id, bm25(node_fts, 10.0, 6.0, 1.0) AS s \
         FROM node_fts WHERE node_fts MATCH ?1 ORDER BY s LIMIT ?2) h \
         JOIN nodes n ON n.id = h.node_id WHERE n.deleted_at IS NULL ORDER BY h.s",
        terms,
        limit,
    )
    .await
}

pub(super) async fn fts_documents(
    pool: &SqlitePool,
    terms: &[String],
    limit: u32,
) -> Result<Vec<Uuid>, StorageError> {
    ranked_ids(
        pool,
        "SELECT h.doc_id AS id FROM (SELECT doc_id, bm25(doc_fts) AS s \
         FROM doc_fts WHERE doc_fts MATCH ?1 ORDER BY s LIMIT ?2) h \
         JOIN documents d ON d.id = h.doc_id WHERE d.deleted_at IS NULL ORDER BY h.s",
        terms,
        limit,
    )
    .await
}

pub(super) async fn snapshot(pool: &SqlitePool) -> Result<SnapshotRows, StorageError> {
    let mut tx = pool.begin().await?;
    let nodes = sqlx::query(
        "SELECT id, handle, type, name FROM nodes WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(node_ref)
    .collect::<Result<_, _>>()?;
    let norms = sqlx::query(
        "SELECT id AS node_id, name_norm AS norm FROM nodes WHERE deleted_at IS NULL \
         UNION ALL SELECT a.node_id, a.alias_norm FROM node_aliases a \
         JOIN nodes n ON n.id = a.node_id WHERE n.deleted_at IS NULL",
    )
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(NormRow {
            node_id: uuid_col(r, "node_id")?,
            norm: r.try_get("norm")?,
        })
    })
    .collect::<Result<_, StorageError>>()?;
    let edges = sqlx::query(
        "SELECT e.src_id, e.dst_id FROM edges e \
         JOIN nodes s ON s.id = e.src_id JOIN nodes d ON d.id = e.dst_id \
         WHERE e.deleted_at IS NULL AND s.deleted_at IS NULL AND d.deleted_at IS NULL",
    )
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(EdgePair {
            src: uuid_col(r, "src_id")?,
            dst: uuid_col(r, "dst_id")?,
        })
    })
    .collect::<Result<_, StorageError>>()?;
    let links = sqlx::query(
        "SELECT nd.node_id, nd.document_id FROM node_documents nd \
         JOIN nodes n ON n.id = nd.node_id JOIN documents d ON d.id = nd.document_id \
         WHERE nd.deleted_at IS NULL AND n.deleted_at IS NULL AND d.deleted_at IS NULL",
    )
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(DocLink {
            node_id: uuid_col(r, "node_id")?,
            doc_id: uuid_col(r, "document_id")?,
        })
    })
    .collect::<Result<_, StorageError>>()?;
    let docs = sqlx::query(
        "SELECT id, handle, kind, COALESCE(occurred_at, \
         strftime('%Y-%m-%d', created_at / 1000, 'unixepoch')) AS date_label, \
         author, client, lang, occurred_at, created_at FROM documents WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(SnapshotDoc {
            doc: doc_ref(r)?,
            author: parse_col::<Author>(r, "author", "unknown author")?,
            client: r.try_get("client")?,
            lang: LangTag::new(&r.try_get::<String, _>("lang")?)
                .map_err(|_| StorageError::Corrupt("bad lang tag"))?,
            occurred_at: r.try_get("occurred_at")?,
            created_at: r.try_get("created_at")?,
        })
    })
    .collect::<Result<_, StorageError>>()?;
    Ok(SnapshotRows {
        nodes,
        norms,
        edges,
        links,
        docs,
    })
}

#[cfg(test)]
mod tests {
    use super::fts5_match;

    #[test]
    fn match_quotes_and_escapes() {
        let terms = ["a\"b".to_owned(), "c".to_owned()];
        assert_eq!(fts5_match(&terms), "\"a\"\"b\" OR \"c\"");
    }
}
