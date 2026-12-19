use std::ffi::OsString;
use std::path::Path;

use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{ConnectOptions, Connection, FromRow};

use super::MigrateError;

mod archive;

pub use archive::{SrcAttachment, SrcBlob, SrcConversation};

const SCHEMA_VERSION: &str = "0012";

#[derive(Debug, FromRow)]
pub struct SrcNode {
    pub id: i64,
    pub type_name: String,
    pub name: String,
    pub aliases: Option<String>,
    pub summary: Option<String>,
    pub created_ms: i64,
}

#[derive(Debug, FromRow)]
pub struct SrcEdge {
    pub id: i64,
    pub src: i64,
    pub dst: i64,
    pub type_name: String,
    pub note: Option<String>,
    pub confidence: f64,
    pub occurred_at: Option<String>,
    pub valid_from: String,
    pub created_date: String,
    pub source_doc: Option<i64>,
    pub created_ms: i64,
}

#[derive(Debug, FromRow)]
pub struct SrcDoc {
    pub id: i64,
    pub kind: String,
    pub text: String,
    pub occurred_at: Option<String>,
    pub created_ms: i64,
}

#[derive(Debug, FromRow)]
pub struct SrcLink {
    pub node_id: i64,
    pub doc_id: i64,
}

#[derive(Debug, FromRow)]
pub struct SrcOriginal {
    pub kind: String,
    pub row_id: i64,
    pub field: String,
    pub lang: String,
    pub text: String,
}

#[derive(Debug, FromRow)]
pub struct SrcSection {
    pub key: String,
    pub content: String,
}

#[derive(Debug, FromRow)]
pub struct SrcProfile {
    pub name: Option<String>,
    pub birth_date: Option<String>,
    pub birthplace: Option<String>,
    pub nationality: Option<String>,
    pub about: Option<String>,
    pub traits_json: String,
    pub talk_to_me: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceCounts {
    pub nodes: u64,
    pub alias_elems: u64,
    pub edges: u64,
    pub documents: u64,
    pub links: u64,
    pub originals: u64,
    pub sections: u64,
    pub profiles: u64,
    pub conversations: u64,
    pub blobs: u64,
    pub attachments: u64,
}

#[derive(Debug)]
pub struct SourceRows {
    pub sha256: String,
    pub counts: SourceCounts,
    pub nodes: Vec<SrcNode>,
    pub edges: Vec<SrcEdge>,
    pub docs: Vec<SrcDoc>,
    pub links: Vec<SrcLink>,
    pub originals: Vec<SrcOriginal>,
    pub sections: Vec<SrcSection>,
    pub profile: Option<SrcProfile>,
    pub conversations: Vec<SrcConversation>,
    pub blobs: Vec<SrcBlob>,
    pub node_attachments: Vec<SrcAttachment>,
    pub doc_attachments: Vec<SrcAttachment>,
}

fn file_sha(path: &Path) -> Result<String, MigrateError> {
    let digest = Sha256::digest(std::fs::read(path)?);
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

pub async fn read_agent_k(path: &Path) -> Result<SourceRows, MigrateError> {
    if !path.is_file() {
        return Err(MigrateError::SourceMissing);
    }
    let mut wal = OsString::from(path);
    wal.push("-wal");
    if let Ok(meta) = std::fs::metadata(&wal)
        && meta.len() > 0
    {
        return Err(MigrateError::PendingWal { bytes: meta.len() });
    }
    let before = file_sha(path)?;
    let mut conn = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .immutable(true)
        .pragma("query_only", "ON")
        .connect()
        .await
        .map_err(MigrateError::Source)?;
    let rows = read_rows(&mut conn).await;
    let _ = conn.close().await;
    let mut rows = rows?;
    archive::verify_files(path, &mut rows.blobs)?;
    if file_sha(path)? != before {
        return Err(MigrateError::SourceChanged);
    }
    rows.sha256 = before;
    Ok(rows)
}

async fn count(conn: &mut SqliteConnection, sql: &'static str) -> Result<u64, MigrateError> {
    let n: i64 = sqlx::query_scalar(sql)
        .fetch_one(conn)
        .await
        .map_err(MigrateError::Source)?;
    Ok(n.max(0) as u64)
}

async fn all<T>(conn: &mut SqliteConnection, sql: &'static str) -> Result<Vec<T>, MigrateError>
where
    T: for<'r> FromRow<'r, sqlx::sqlite::SqliteRow> + Send + Unpin,
{
    sqlx::query_as(sql)
        .fetch_all(conn)
        .await
        .map_err(MigrateError::Source)
}

fn stamped(
    table: &'static str,
    rows: impl Iterator<Item = (i64, i64)>,
) -> Result<(), MigrateError> {
    for (id, ms) in rows {
        if ms < 0 {
            return Err(MigrateError::BadSource {
                table,
                id,
                what: "missing or unparsable timestamp",
            });
        }
    }
    Ok(())
}

async fn read_rows(conn: &mut SqliteConnection) -> Result<SourceRows, MigrateError> {
    let found: Option<String> = sqlx::query_scalar("SELECT version_num FROM alembic_version")
        .fetch_optional(&mut *conn)
        .await
        .map_err(MigrateError::Source)?;
    if found.as_deref() != Some(SCHEMA_VERSION) {
        return Err(MigrateError::Unsupported {
            found: found.unwrap_or_default(),
        });
    }
    let ended: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM edges WHERE valid_until IS NOT NULL ORDER BY id LIMIT 1",
    )
    .fetch_optional(&mut *conn)
    .await
    .map_err(MigrateError::Source)?;
    if let Some(id) = ended {
        return Err(MigrateError::BadSource {
            table: "edges",
            id,
            what: "valid_until is set",
        });
    }
    let counts = SourceCounts {
        nodes: count(conn, "SELECT count(*) FROM nodes").await?,
        alias_elems: count(
            conn,
            "SELECT coalesce(sum(json_array_length(aliases)), 0) FROM nodes WHERE aliases IS NOT NULL",
        )
        .await?,
        edges: count(conn, "SELECT count(*) FROM edges").await?,
        documents: count(conn, "SELECT count(*) FROM documents").await?,
        links: count(conn, "SELECT count(*) FROM node_document").await?,
        originals: count(conn, "SELECT count(*) FROM translation_originals").await?,
        sections: count(conn, "SELECT count(*) FROM persona_sections").await?,
        profiles: count(conn, "SELECT count(*) FROM user_profile").await?,
        conversations: count(conn, "SELECT count(*) FROM conversations").await?,
        blobs: count(conn, "SELECT count(*) FROM blobs").await?,
        attachments: count(conn, "SELECT count(*) FROM node_attachment").await?
            + count(conn, "SELECT count(*) FROM document_attachment").await?,
    };
    let nodes: Vec<SrcNode> = all(
        conn,
        "SELECT n.id, t.name AS type_name, n.canonical_name AS name, n.aliases, n.summary, \
         coalesce(unixepoch(n.created_at) * 1000, -1) AS created_ms \
         FROM nodes n JOIN node_types t ON t.id = n.type_id ORDER BY n.id",
    )
    .await?;
    let edges: Vec<SrcEdge> = all(
        conn,
        "SELECT e.id, e.src_id AS src, e.dst_id AS dst, t.name AS type_name, e.note, e.confidence, \
         e.occurred_at, e.valid_from, substr(e.created_at, 1, 10) AS created_date, \
         e.source_doc_id AS source_doc, coalesce(unixepoch(e.created_at) * 1000, -1) AS created_ms \
         FROM edges e JOIN edge_types t ON t.id = e.type_id ORDER BY e.id",
    )
    .await?;
    let docs: Vec<SrcDoc> = all(
        conn,
        "SELECT id, kind, text, occurred_at, coalesce(unixepoch(created_at) * 1000, -1) AS created_ms \
         FROM documents ORDER BY id",
    )
    .await?;
    stamped("nodes", nodes.iter().map(|r| (r.id, r.created_ms)))?;
    stamped("edges", edges.iter().map(|r| (r.id, r.created_ms)))?;
    stamped("documents", docs.iter().map(|r| (r.id, r.created_ms)))?;
    let archive = archive::read(conn).await?;
    Ok(SourceRows {
        sha256: String::new(),
        counts,
        nodes,
        edges,
        docs,
        links: all(
            conn,
            "SELECT node_id, document_id AS doc_id FROM node_document ORDER BY node_id, document_id",
        )
        .await?,
        originals: all(
            conn,
            "SELECT kind, row_id, field, source_lang AS lang, text FROM translation_originals \
             ORDER BY kind, row_id, field",
        )
        .await?,
        sections: all(
            conn,
            "SELECT key, content_markdown AS content FROM persona_sections ORDER BY key",
        )
        .await?,
        profile: all::<SrcProfile>(
            conn,
            "SELECT name, birth_date, birthplace, nationality, about, traits_json, talk_to_me \
             FROM user_profile WHERE id = 1",
        )
        .await?
        .into_iter()
        .next(),
        conversations: archive.conversations,
        blobs: archive.blobs,
        node_attachments: archive.node_attachments,
        doc_attachments: archive.doc_attachments,
    })
}
