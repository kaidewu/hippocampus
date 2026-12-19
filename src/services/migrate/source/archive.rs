use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use sqlx::FromRow;
use sqlx::sqlite::SqliteConnection;

use super::{MigrateError, all, stamped};
use crate::domain::is_sha256_hex;

#[derive(Debug, FromRow)]
pub struct SrcConversation {
    pub id: i64,
    pub source: String,
    pub title: String,
    pub content: String,
    pub project: Option<String>,
    pub external_id: Option<String>,
    pub session_id: Option<String>,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    pub msg_count: Option<i64>,
    pub created_ms: i64,
}

#[derive(Debug, FromRow)]
pub struct SrcBlob {
    pub id: i64,
    pub sha256: String,
    pub mime: String,
    pub ext: String,
    pub size: i64,
    pub retention: String,
    pub created_ms: i64,
    #[sqlx(skip)]
    pub path: PathBuf,
}

#[derive(Debug, FromRow)]
pub struct SrcAttachment {
    pub id: i64,
    pub owner_id: i64,
    pub sha256: String,
    pub caption: Option<String>,
    pub created_ms: i64,
}

#[derive(Debug)]
pub struct ArchiveRows {
    pub conversations: Vec<SrcConversation>,
    pub blobs: Vec<SrcBlob>,
    pub node_attachments: Vec<SrcAttachment>,
    pub doc_attachments: Vec<SrcAttachment>,
}

async fn attachments(
    conn: &mut SqliteConnection,
    table: &'static str,
    sql: &'static str,
) -> Result<Vec<SrcAttachment>, MigrateError> {
    let rows: Vec<SrcAttachment> = all(conn, sql).await?;
    stamped(table, rows.iter().map(|r| (r.id, r.created_ms)))?;
    Ok(rows)
}

pub async fn read(conn: &mut SqliteConnection) -> Result<ArchiveRows, MigrateError> {
    let conversations: Vec<SrcConversation> = all(
        conn,
        "SELECT id, source, title, content, project, external_id, session_id, \
         CASE WHEN started_at IS NULL THEN NULL ELSE \
           coalesce(CAST(round(unixepoch(started_at, 'subsec') * 1000) AS INTEGER), -1) END AS started_ms, \
         CASE WHEN ended_at IS NULL THEN NULL ELSE \
           coalesce(CAST(round(unixepoch(ended_at, 'subsec') * 1000) AS INTEGER), -1) END AS ended_ms, \
         msg_count, coalesce(unixepoch(created_at) * 1000, -1) AS created_ms \
         FROM conversations ORDER BY id",
    )
    .await?;
    let times = conversations.iter().flat_map(|c| {
        [c.started_ms, c.ended_ms]
            .into_iter()
            .flatten()
            .map(|ms| (c.id, ms))
            .chain([(c.id, c.created_ms)])
    });
    stamped("conversations", times)?;
    let blobs: Vec<SrcBlob> = all(
        conn,
        "SELECT rowid AS id, sha256, mime, ext, size_bytes AS size, retention, \
         coalesce(unixepoch(created_at) * 1000, -1) AS created_ms FROM blobs ORDER BY rowid",
    )
    .await?;
    stamped("blobs", blobs.iter().map(|r| (r.id, r.created_ms)))?;
    Ok(ArchiveRows {
        conversations,
        blobs,
        node_attachments: attachments(
            conn,
            "node_attachment",
            "SELECT rowid AS id, node_id AS owner_id, sha256, caption, \
             coalesce(unixepoch(created_at) * 1000, -1) AS created_ms \
             FROM node_attachment ORDER BY rowid",
        )
        .await?,
        doc_attachments: attachments(
            conn,
            "document_attachment",
            "SELECT rowid AS id, document_id AS owner_id, sha256, caption, \
             coalesce(unixepoch(created_at) * 1000, -1) AS created_ms \
             FROM document_attachment ORDER BY rowid",
        )
        .await?,
    })
}

fn bad(id: i64, what: &'static str) -> MigrateError {
    MigrateError::BadSource {
        table: "blobs",
        id,
        what,
    }
}

fn is_ext(s: &str) -> bool {
    (1..=5).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

fn sha_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn verify_files(source: &Path, blobs: &mut [SrcBlob]) -> Result<(), MigrateError> {
    let dir = source.parent().unwrap_or(Path::new("")).join("blobs");
    for b in blobs {
        if !is_sha256_hex(&b.sha256) {
            return Err(bad(b.id, "bad blob hash"));
        }
        if !is_ext(&b.ext) {
            return Err(bad(b.id, "bad blob extension"));
        }
        if b.retention != "permanent" {
            return Err(bad(b.id, "ephemeral blob"));
        }
        let path = dir.join(format!("{}.{}", b.sha256, b.ext));
        let bytes = std::fs::read(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => bad(b.id, "blob file missing"),
            _ => MigrateError::Io(e),
        })?;
        if i64::try_from(bytes.len()).ok() != Some(b.size) {
            return Err(bad(b.id, "blob size mismatch"));
        }
        if sha_hex(&bytes) != b.sha256 {
            return Err(bad(b.id, "blob hash mismatch"));
        }
        b.path = path;
    }
    Ok(())
}
