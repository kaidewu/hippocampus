use std::collections::HashMap;

use sqlx::{Row, SqlitePool};
use uuid::Uuid;

use super::{parse_col, uuid_col};
use crate::domain::NodeType;
use crate::storage::{
    ChunkVector, DocSource, EmbedOwner, EmbedSources, NodeSource, OwnerVectors, StorageError,
};

impl EmbedOwner {
    fn as_str(self) -> &'static str {
        match self {
            EmbedOwner::Node => "node",
            EmbedOwner::Document => "doc",
        }
    }

    fn from_db(s: &str) -> Result<Self, StorageError> {
        match s {
            "node" => Ok(EmbedOwner::Node),
            "doc" => Ok(EmbedOwner::Document),
            _ => Err(StorageError::Corrupt("unknown embedding owner")),
        }
    }
}

fn encode(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|f| f.to_le_bytes()).collect()
}

fn decode(bytes: &[u8]) -> Result<Vec<f32>, StorageError> {
    let (words, rest) = bytes.as_chunks::<4>();
    if !rest.is_empty() {
        return Err(StorageError::Corrupt("bad vector"));
    }
    Ok(words.iter().map(|w| f32::from_le_bytes(*w)).collect())
}

pub(super) async fn sources(pool: &SqlitePool) -> Result<EmbedSources, StorageError> {
    let mut tx = pool.begin().await?;
    let node_rows = sqlx::query(
        "SELECT id, type, name, summary FROM nodes WHERE deleted_at IS NULL ORDER BY id",
    )
    .fetch_all(&mut *tx)
    .await?;
    let alias_rows = sqlx::query(
        "SELECT a.node_id, a.alias FROM node_aliases a JOIN nodes n ON n.id = a.node_id \
         WHERE n.deleted_at IS NULL ORDER BY a.node_id, a.alias_norm",
    )
    .fetch_all(&mut *tx)
    .await?;
    let doc_rows = sqlx::query(
        "SELECT id, text_hash FROM documents WHERE deleted_at IS NULL \
         ORDER BY created_at DESC, id",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut aliases: HashMap<Uuid, Vec<String>> = HashMap::new();
    for r in &alias_rows {
        aliases
            .entry(uuid_col(r, "node_id")?)
            .or_default()
            .push(r.try_get("alias")?);
    }
    let nodes = node_rows
        .iter()
        .map(|r| {
            let id = uuid_col(r, "id")?;
            Ok(NodeSource {
                id,
                node_type: parse_col::<NodeType>(r, "type", "unknown node type")?,
                name: r.try_get("name")?,
                aliases: aliases.remove(&id).unwrap_or_default(),
                summary: r.try_get("summary")?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    let docs = doc_rows
        .iter()
        .map(|r| {
            Ok(DocSource {
                id: uuid_col(r, "id")?,
                text_hash: r.try_get("text_hash")?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    Ok(EmbedSources { nodes, docs })
}

pub(super) async fn load(
    pool: &SqlitePool,
    index_version: &str,
) -> Result<Vec<OwnerVectors>, StorageError> {
    let rows = sqlx::query(
        "SELECT owner_id, owner, start_char, end_char, content_hash, vector FROM embeddings \
         WHERE index_version = ?1 ORDER BY owner_id, chunk",
    )
    .bind(index_version)
    .fetch_all(pool)
    .await?;
    let mut out: Vec<OwnerVectors> = Vec::new();
    for r in &rows {
        let id = uuid_col(r, "owner_id")?;
        let chunk = ChunkVector {
            start: u32::try_from(r.try_get::<i64, _>("start_char")?)
                .map_err(|_| StorageError::Corrupt("bad chunk span"))?,
            end: u32::try_from(r.try_get::<i64, _>("end_char")?)
                .map_err(|_| StorageError::Corrupt("bad chunk span"))?,
            vector: decode(&r.try_get::<Vec<u8>, _>("vector")?)?,
        };
        match out.last_mut() {
            Some(last) if last.id == id => last.chunks.push(chunk),
            _ => out.push(OwnerVectors {
                owner: EmbedOwner::from_db(&r.try_get::<String, _>("owner")?)?,
                id,
                content_hash: r.try_get("content_hash")?,
                chunks: vec![chunk],
            }),
        }
    }
    Ok(out)
}

pub(super) async fn put(
    pool: &SqlitePool,
    index_version: &str,
    batch: &[OwnerVectors],
) -> Result<(), StorageError> {
    let mut tx = pool.begin().await?;
    for o in batch {
        let live: bool = sqlx::query_scalar(match o.owner {
            EmbedOwner::Node => {
                "SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1 AND deleted_at IS NULL)"
            }
            EmbedOwner::Document => {
                "SELECT EXISTS(SELECT 1 FROM documents WHERE id = ?1 AND deleted_at IS NULL)"
            }
        })
        .bind(o.id)
        .fetch_one(&mut *tx)
        .await?;
        if !live {
            continue;
        }
        sqlx::query("DELETE FROM embeddings WHERE owner_id = ?1")
            .bind(o.id)
            .execute(&mut *tx)
            .await?;
        for (i, c) in o.chunks.iter().enumerate() {
            sqlx::query(
                "INSERT INTO embeddings \
                 (owner_id, chunk, owner, start_char, end_char, content_hash, index_version, vector) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )
            .bind(o.id)
            .bind(i as i64)
            .bind(o.owner.as_str())
            .bind(i64::from(c.start))
            .bind(i64::from(c.end))
            .bind(&o.content_hash)
            .bind(index_version)
            .bind(encode(&c.vector))
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

pub(super) async fn prune(pool: &SqlitePool) -> Result<u64, StorageError> {
    let res = sqlx::query(
        "DELETE FROM embeddings WHERE \
         (owner = 'node' AND owner_id NOT IN (SELECT id FROM nodes WHERE deleted_at IS NULL)) \
         OR (owner = 'doc' AND owner_id NOT IN (SELECT id FROM documents WHERE deleted_at IS NULL))",
    )
    .execute(pool)
    .await?;
    Ok(res.rows_affected())
}
