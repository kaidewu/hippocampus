use std::collections::HashMap;

use sqlx::postgres::PgRow;
use sqlx::{PgExecutor, PgPool, Row};
use uuid::Uuid;

use super::{node_ref, parse_col, thread_statement, uuid_col};
use crate::domain::{Hlc, PersonaSection};
use crate::storage::{BriefRows, DocDate, PersonaRow, SelfRow, StorageError, TermRow, ThreadRow};

fn persona_row(row: &PgRow) -> Result<PersonaRow, StorageError> {
    let rev = parse_col::<String>(row, "updated_hlc", "bad hlc in persona")?;
    Ok(PersonaRow {
        section: parse_col(row, "key", "unknown persona section")?,
        content: row.try_get("content")?,
        updated_by: row.try_get("updated_by")?,
        rev: Hlc::parse(&rev).map_err(|_| StorageError::Corrupt("bad hlc in persona"))?,
    })
}

pub(super) async fn get<'e>(
    e: impl PgExecutor<'e>,
    s: PersonaSection,
) -> Result<Option<PersonaRow>, StorageError> {
    let row =
        sqlx::query("SELECT key, content, updated_by, updated_hlc FROM persona WHERE key = $1")
            .bind(s.as_str())
            .fetch_optional(e)
            .await?;
    row.as_ref().map(persona_row).transpose()
}

pub(super) async fn put<'e>(e: impl PgExecutor<'e>, row: &PersonaRow) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO persona (key, content, updated_by, updated_hlc) VALUES ($1, $2, $3, $4) \
         ON CONFLICT(key) DO UPDATE SET content = excluded.content, \
         updated_by = excluded.updated_by, updated_hlc = excluded.updated_hlc",
    )
    .bind(row.section.as_str())
    .bind(&row.content)
    .bind(&row.updated_by)
    .bind(row.rev.encode())
    .execute(e)
    .await?;
    Ok(())
}

pub(super) async fn brief(pool: &PgPool) -> Result<BriefRows, StorageError> {
    let persona = sqlx::query("SELECT key, content, updated_by, updated_hlc FROM persona")
        .fetch_all(pool)
        .await?
        .iter()
        .map(persona_row)
        .collect::<Result<_, _>>()?;
    let self_row = sqlx::query(
        "SELECT id, handle, type, name, summary FROM nodes \
         WHERE type = 'Self' AND deleted_at IS NULL ORDER BY id LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    let self_node = match self_row {
        Some(r) => Some(SelfRow {
            node: node_ref(&r)?,
            summary: r.try_get("summary")?,
        }),
        None => None,
    };
    let term_rows = sqlx::query(
        "SELECT id, name, summary FROM nodes WHERE type = 'Term' AND deleted_at IS NULL \
         ORDER BY name_norm, id",
    )
    .fetch_all(pool)
    .await?;
    let alias_rows = sqlx::query(
        "SELECT a.node_id, a.alias FROM node_aliases a JOIN nodes n ON n.id = a.node_id \
         WHERE n.type = 'Term' AND n.deleted_at IS NULL ORDER BY a.node_id, a.alias_norm",
    )
    .fetch_all(pool)
    .await?;
    let mut aliases: HashMap<Uuid, Vec<String>> = HashMap::new();
    for r in &alias_rows {
        aliases
            .entry(uuid_col(r, "node_id")?)
            .or_default()
            .push(r.try_get("alias")?);
    }
    let terms = term_rows
        .iter()
        .map(|r| {
            Ok(TermRow {
                aliases: aliases.remove(&uuid_col(r, "id")?).unwrap_or_default(),
                name: r.try_get("name")?,
                summary: r.try_get("summary")?,
            })
        })
        .collect::<Result<_, StorageError>>()?;
    let threads = open_threads(pool).await?;
    let counts = sqlx::query(
        "SELECT (SELECT count(*) FROM nodes WHERE deleted_at IS NULL) AS nodes, \
         (SELECT count(*) FROM documents WHERE deleted_at IS NULL) AS docs",
    )
    .fetch_one(pool)
    .await?;
    Ok(BriefRows {
        persona,
        self_node,
        terms,
        threads,
        nodes: counts.try_get::<i64, _>("nodes")? as u64,
        docs: counts.try_get::<i64, _>("docs")? as u64,
    })
}

async fn open_threads(pool: &PgPool) -> Result<Vec<ThreadRow>, StorageError> {
    let thread_rows = sqlx::query(
        "SELECT id, handle, type, name, summary, created_at, thread_status, thread_stated_at \
         FROM nodes WHERE type = 'OpenThread' AND deleted_at IS NULL \
         AND COALESCE(thread_status, 'open') = 'open'",
    )
    .fetch_all(pool)
    .await?;
    let doc_rows = sqlx::query(
        "SELECT nd.node_id, d.occurred_at, d.created_at FROM node_documents nd \
         JOIN nodes n ON n.id = nd.node_id JOIN documents d ON d.id = nd.document_id \
         WHERE n.type = 'OpenThread' AND COALESCE(n.thread_status, 'open') = 'open' \
         AND n.deleted_at IS NULL AND nd.deleted_at IS NULL AND d.deleted_at IS NULL",
    )
    .fetch_all(pool)
    .await?;
    let mut docs: HashMap<Uuid, Vec<DocDate>> = HashMap::new();
    for r in &doc_rows {
        docs.entry(uuid_col(r, "node_id")?)
            .or_default()
            .push(DocDate {
                occurred_at: r.try_get("occurred_at")?,
                created_at: r.try_get("created_at")?,
            });
    }
    thread_rows
        .iter()
        .map(|r| {
            let node = node_ref(r)?;
            Ok(ThreadRow {
                docs: docs.remove(&node.id).unwrap_or_default(),
                node,
                summary: r.try_get("summary")?,
                created_at: r.try_get("created_at")?,
                statement: thread_statement(r)?,
            })
        })
        .collect()
}

pub(super) async fn dismissed(
    pool: &PgPool,
    s: PersonaSection,
) -> Result<Vec<(Hlc, String)>, StorageError> {
    let rows = sqlx::query_scalar::<_, String>(
        "SELECT key FROM local_meta WHERE key COLLATE \"C\" >= $1 AND key COLLATE \"C\" < $2 \
         ORDER BY key COLLATE \"C\"",
    )
    .bind(format!("persona_dismissed:{}:", s.as_str()))
    .bind(format!("persona_dismissed:{};", s.as_str()))
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().filter_map(|k| parse_dismissed(k)).collect())
}

fn parse_dismissed(key: &str) -> Option<(Hlc, String)> {
    let mut parts = key.splitn(4, ':');
    let (_, _, rev, device) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    Some((Hlc::parse(rev).ok()?, device.to_owned()))
}

pub(super) async fn dismiss(
    pool: &PgPool,
    s: PersonaSection,
    rev: Hlc,
    device: &str,
) -> Result<(), StorageError> {
    sqlx::query("INSERT INTO local_meta (key, value) VALUES ($1, '1') ON CONFLICT DO NOTHING")
        .bind(format!(
            "persona_dismissed:{}:{}:{device}",
            s.as_str(),
            rev.encode()
        ))
        .execute(pool)
        .await?;
    Ok(())
}
