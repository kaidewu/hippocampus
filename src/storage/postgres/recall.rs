use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::{begin_snapshot, doc_ref, node_ref, parse_col, uuid_col};
use crate::domain::{Author, LangTag};
use crate::storage::{DocLink, EdgePair, NormRow, SnapshotDoc, SnapshotRows, StorageError};

macro_rules! ranked_query {
    ($table:literal, $id:literal) => {
        concat!(
            "WITH query AS (SELECT tsquery_or_agg(q) AS q FROM (\
                 SELECT phraseto_tsquery('simple', h_unaccent(term)) AS q \
                 FROM unnest($1::text[]) AS term\
             ) AS phrases WHERE q::text <> '') \
             SELECT ",
            $id,
            " AS id FROM ",
            $table,
            " CROSS JOIN query \
             WHERE tsv @@ q ORDER BY ts_rank('{0,0.1,0.6,1.0}', tsv, q) DESC, id LIMIT $2"
        )
    };
}

async fn ranked_ids(
    pool: &PgPool,
    sql: &'static str,
    terms: &[String],
    limit: u32,
) -> Result<Vec<Uuid>, StorageError> {
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar(sql)
        .bind(terms)
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?)
}

pub(super) async fn fts_nodes(
    pool: &PgPool,
    terms: &[String],
    limit: u32,
) -> Result<Vec<Uuid>, StorageError> {
    ranked_ids(pool, ranked_query!("node_fts", "node_id"), terms, limit).await
}

pub(super) async fn fts_documents(
    pool: &PgPool,
    terms: &[String],
    limit: u32,
) -> Result<Vec<Uuid>, StorageError> {
    ranked_documents(pool, terms, limit).await
}

// Mirrors SQLite FTS5 bm25 (k1 = 1.2, b = 0.75, idf clamped to 1e-6) with the
// same phrase-per-term matching. A phrase term takes the minimum tf of its
// lexemes and df from the phrase match itself.
// ponytail: scans every doc_fts row per query for avgdl (~240 ms per 3k dense docs); cache stats if it hurts.
const DOC_BM25: &str = "\
WITH terms AS (\
    SELECT row_number() OVER () AS tid, phraseto_tsquery('simple', h_unaccent(term)) AS q, \
           to_tsvector('simple', h_unaccent(term)) AS tv \
    FROM unnest($1::text[]) AS term\
), valid AS (SELECT * FROM terms WHERE q::text <> ''), \
lens AS MATERIALIZED (\
    SELECT f.doc_id, f.tsv, \
           (SELECT coalesce(sum(coalesce(array_length(u.positions, 1), 1)), 0) \
            FROM unnest(f.tsv) AS u)::float8 AS dl \
    FROM doc_fts f\
), corpus AS MATERIALIZED (SELECT count(*)::float8 AS n, avg(dl)::float8 AS avgdl FROM lens), \
dfs AS MATERIALIZED (\
    SELECT v.tid, count(f.doc_id)::float8 AS df \
    FROM valid v LEFT JOIN doc_fts f ON f.tsv @@ v.q GROUP BY v.tid\
), scored AS (\
    SELECT l.doc_id, \
           greatest(ln((c.n - d.df + 0.5) / (d.df + 0.5)), 1e-6) \
           * m.tf * 2.2 / (m.tf + 1.2 * (0.25 + 0.75 * l.dl / c.avgdl)) AS s \
    FROM lens l CROSS JOIN corpus c \
    JOIN valid v ON l.tsv @@ v.q \
    JOIN dfs d ON d.tid = v.tid \
    CROSS JOIN LATERAL (\
        SELECT min(coalesce(array_length(u.positions, 1), 1))::float8 AS tf \
        FROM unnest(v.tv) AS w JOIN unnest(l.tsv) AS u ON u.lexeme = w.lexeme\
    ) m\
) \
SELECT doc_id FROM scored GROUP BY doc_id ORDER BY sum(s) DESC, doc_id LIMIT $2";

async fn ranked_documents(
    pool: &PgPool,
    terms: &[String],
    limit: u32,
) -> Result<Vec<Uuid>, StorageError> {
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar(DOC_BM25)
        .bind(terms)
        .bind(i64::from(limit))
        .fetch_all(pool)
        .await?)
}

pub(super) async fn snapshot(pool: &PgPool) -> Result<SnapshotRows, StorageError> {
    let mut tx = begin_snapshot(pool).await?;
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
         to_char(to_timestamp(created_at / 1000.0) AT TIME ZONE 'UTC', 'YYYY-MM-DD')) AS date_label, \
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
    tx.commit().await?;
    Ok(SnapshotRows {
        nodes,
        norms,
        edges,
        links,
        docs,
    })
}
