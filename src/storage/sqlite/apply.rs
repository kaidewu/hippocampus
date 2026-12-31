use std::collections::BTreeMap;

use sqlx::sqlite::{SqlitePool, SqliteRow};
use sqlx::{Row, SqliteConnection, SqliteExecutor};
use uuid::Uuid;

use super::{parse_col, uuid_col};
use crate::domain::change::{EdgeCreate, PersonaSet};
use crate::domain::{Change, ChangeRecord, Hlc, NodeType, PersonaSection, SCRUBBED_PAYLOAD, Stamp};
use crate::domain::{RedactTarget, blob_id};
use crate::domain::{StampField, StampRule, persona_id};
use crate::storage::{
    ConversationRef, EdgeOrigin, LoggedChange, NewAttachment, NewBlob, NewConversation,
    NewDocument, NewEdge, NewOriginal, NodeKey, PersonaVersion, StorageError,
};

fn parse_hlc(row: &SqliteRow) -> Result<Hlc, StorageError> {
    Hlc::parse(&row.try_get::<String, _>("hlc")?)
        .map_err(|_| StorageError::Corrupt("bad hlc in changes"))
}

pub(super) fn logged(row: &SqliteRow) -> Result<LoggedChange, StorageError> {
    let entity: String = row.try_get("entity")?;
    let op: String = row.try_get("op")?;
    let payload: String = row.try_get("payload")?;
    let change = Change::from_parts(&entity, &op, uuid_col(row, "entity_id")?, &payload)
        .map_err(|_| StorageError::Corrupt("undecodable change"))?;
    Ok(LoggedChange {
        seq: row.try_get("seq")?,
        record: ChangeRecord {
            change_id: uuid_col(row, "change_id")?,
            device_id: row.try_get("device_id")?,
            hlc: parse_hlc(row)?,
            change,
        },
    })
}

pub(super) async fn changes_after<'e>(
    e: impl SqliteExecutor<'e>,
    after_seq: i64,
    limit: u32,
) -> Result<Vec<LoggedChange>, StorageError> {
    let rows = sqlx::query(
        "SELECT seq, change_id, device_id, hlc, entity, entity_id, op, payload \
         FROM changes WHERE seq > ?1 ORDER BY seq LIMIT ?2",
    )
    .bind(after_seq)
    .bind(i64::from(limit))
    .fetch_all(e)
    .await?;
    rows.iter().map(logged).collect()
}

pub(super) async fn pending_changes<'e>(
    e: impl SqliteExecutor<'e>,
    limit: u32,
) -> Result<Vec<LoggedChange>, StorageError> {
    let rows = sqlx::query(
        "SELECT seq, change_id, device_id, hlc, entity, entity_id, op, payload \
         FROM changes WHERE pushed = 0 ORDER BY seq LIMIT ?1",
    )
    .bind(i64::from(limit))
    .fetch_all(e)
    .await?;
    rows.iter().map(logged).collect()
}

pub(super) async fn pending_count<'e>(e: impl SqliteExecutor<'e>) -> Result<u64, StorageError> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM changes WHERE pushed = 0")
        .fetch_one(e)
        .await?;
    Ok(n as u64)
}

pub(super) async fn mark_pushed<'e>(
    e: impl SqliteExecutor<'e>,
    up_to_seq: i64,
) -> Result<u64, StorageError> {
    let done = sqlx::query("UPDATE changes SET pushed = 1 WHERE pushed = 0 AND seq <= ?1")
        .bind(up_to_seq)
        .execute(e)
        .await?;
    Ok(done.rows_affected())
}

pub(super) async fn pull_cursor<'e>(e: impl SqliteExecutor<'e>) -> Result<i64, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT pull_cursor FROM sync_state WHERE id = 1")
            .fetch_one(e)
            .await?,
    )
}

pub(super) async fn changes_head<'e>(e: impl SqliteExecutor<'e>) -> Result<i64, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT coalesce(max(seq), 0) FROM changes")
            .fetch_one(e)
            .await?,
    )
}

pub(super) async fn has_change<'e>(
    e: impl SqliteExecutor<'e>,
    entity_id: Uuid,
) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM changes WHERE entity_id = ?1)")
            .bind(entity_id)
            .fetch_one(e)
            .await?,
    )
}

pub(super) async fn blob_hashes<'e>(
    e: impl SqliteExecutor<'e>,
) -> Result<Vec<(String, i64)>, StorageError> {
    Ok(
        sqlx::query_as("SELECT sha256, size FROM blobs ORDER BY sha256")
            .fetch_all(e)
            .await?,
    )
}

pub(super) async fn blob_size<'e>(
    e: impl SqliteExecutor<'e>,
    sha256: &str,
) -> Result<Option<i64>, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT size FROM blobs WHERE sha256 = ?1")
            .bind(sha256)
            .fetch_optional(e)
            .await?,
    )
}

pub(super) async fn set_pull_cursor(
    c: &mut SqliteConnection,
    cursor: i64,
) -> Result<(), StorageError> {
    sqlx::query("UPDATE sync_state SET pull_cursor = ?1 WHERE id = 1")
        .bind(cursor)
        .execute(c)
        .await?;
    Ok(())
}

pub(super) async fn persona_versions<'e>(
    e: impl SqliteExecutor<'e>,
    s: PersonaSection,
) -> Result<Vec<PersonaVersion>, StorageError> {
    let rows = sqlx::query(
        "SELECT hlc, device_id, payload FROM changes \
         WHERE entity = 'persona' AND entity_id = ?1 AND payload <> 'null' \
         ORDER BY hlc DESC, device_id DESC",
    )
    .bind(persona_id(s))
    .fetch_all(e)
    .await?;
    rows.iter()
        .map(|r| {
            let set: PersonaSet = serde_json::from_str(&r.try_get::<String, _>("payload")?)?;
            Ok(PersonaVersion {
                rev: parse_hlc(r)?,
                device_id: r.try_get("device_id")?,
                client: set.client,
                base_rev: Hlc::parse(&set.base_rev)
                    .map_err(|_| StorageError::Corrupt("bad base_rev in persona change"))?,
                content: set.content,
            })
        })
        .collect()
}

pub(super) async fn append_applied(
    c: &mut SqliteConnection,
    rec: &ChangeRecord,
    scrub: bool,
) -> Result<bool, StorageError> {
    let payload = if scrub {
        SCRUBBED_PAYLOAD.to_owned()
    } else {
        rec.change.payload_json()?
    };
    let done = sqlx::query(
        "INSERT OR IGNORE INTO changes \
         (change_id, device_id, hlc, entity, entity_id, op, payload, pushed) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1)",
    )
    .bind(rec.change_id)
    .bind(&rec.device_id)
    .bind(rec.hlc.encode())
    .bind(rec.change.entity())
    .bind(rec.change.entity_id())
    .bind(rec.change.op())
    .bind(payload)
    .execute(c)
    .await?;
    Ok(done.rows_affected() > 0)
}

pub(super) async fn scrub_changes(
    c: &mut SqliteConnection,
    entity_id: Uuid,
) -> Result<u64, StorageError> {
    let done =
        sqlx::query("UPDATE changes SET payload = 'null' WHERE entity_id = ?1 AND op <> 'redact'")
            .bind(entity_id)
            .execute(c)
            .await?;
    Ok(done.rows_affected())
}

pub(super) async fn claim(
    c: &mut SqliteConnection,
    key: Uuid,
    f: StampField,
    s: &Stamp,
    r: StampRule,
) -> Result<bool, StorageError> {
    let sql = match r {
        StampRule::Later => {
            "INSERT INTO stamps (key, field, hlc, device_id) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (key, field) DO UPDATE SET hlc = excluded.hlc, device_id = excluded.device_id \
             WHERE excluded.hlc > stamps.hlc \
             OR (excluded.hlc = stamps.hlc AND excluded.device_id > stamps.device_id)"
        }
        StampRule::Earlier => {
            "INSERT INTO stamps (key, field, hlc, device_id) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (key, field) DO UPDATE SET hlc = excluded.hlc, device_id = excluded.device_id \
             WHERE excluded.hlc < stamps.hlc \
             OR (excluded.hlc = stamps.hlc AND excluded.device_id < stamps.device_id)"
        }
    };
    let done = sqlx::query(sql)
        .bind(key)
        .bind(f.as_str())
        .bind(s.hlc.encode())
        .bind(&s.device_id)
        .execute(c)
        .await?;
    Ok(done.rows_affected() > 0)
}

pub(super) async fn edge_origin(
    c: &mut SqliteConnection,
    edge_id: Uuid,
) -> Result<Option<EdgeOrigin>, StorageError> {
    let payload: Option<String> = sqlx::query_scalar(
        "SELECT payload FROM changes \
         WHERE entity = 'edge' AND op = 'create' AND entity_id = ?1 AND payload <> 'null' \
         ORDER BY seq LIMIT 1",
    )
    .bind(edge_id)
    .fetch_optional(c)
    .await?;
    payload
        .map(|p| {
            let e: EdgeCreate = serde_json::from_str(&p)?;
            Ok(EdgeOrigin {
                src: e.src_id,
                dst: e.dst_id,
                edge_type: e.edge_type,
            })
        })
        .transpose()
}

async fn entity_changes(
    c: &mut SqliteConnection,
    entity_id: Uuid,
    into: &mut BTreeMap<i64, ChangeRecord>,
) -> Result<(), StorageError> {
    let rows = sqlx::query(
        "SELECT seq, change_id, device_id, hlc, entity, entity_id, op, payload FROM changes \
         WHERE entity_id = ?1 AND payload <> 'null' AND op <> 'redact'",
    )
    .bind(entity_id)
    .fetch_all(c)
    .await?;
    for row in &rows {
        let l = logged(row)?;
        into.insert(l.seq, l.record);
    }
    Ok(())
}

pub(super) async fn incident_edges(
    c: &mut SqliteConnection,
    node: Uuid,
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT entity_id FROM changes \
         WHERE entity = 'edge' AND op = 'create' AND payload <> 'null' \
         AND (json_extract(payload, '$.src_id') = ?1 OR json_extract(payload, '$.dst_id') = ?1)",
    )
    .bind(node.hyphenated().to_string())
    .fetch_all(c)
    .await?)
}

pub(super) async fn attachment_blobs(
    c: &mut SqliteConnection,
    owner: Uuid,
) -> Result<Vec<String>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT json_extract(payload, '$.blob_sha256') FROM changes \
         WHERE entity = 'attachment' AND op = 'add' AND entity_id = ?1 AND payload <> 'null'",
    )
    .bind(owner)
    .fetch_all(c)
    .await?)
}

pub(super) async fn kill_blob(c: &mut SqliteConnection, sha256: &str) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM attachments WHERE blob_sha256 = ?1")
        .bind(sha256)
        .execute(&mut *c)
        .await?;
    sqlx::query("UPDATE conversations SET raw_sha256 = NULL WHERE raw_sha256 = ?1")
        .bind(sha256)
        .execute(&mut *c)
        .await?;
    sqlx::query("DELETE FROM stamps WHERE key = ?1")
        .bind(blob_id(sha256))
        .execute(&mut *c)
        .await?;
    sqlx::query("DELETE FROM blobs WHERE sha256 = ?1")
        .bind(sha256)
        .execute(c)
        .await?;
    Ok(())
}

pub(super) async fn request_purge(c: &mut SqliteConnection) -> Result<(), StorageError> {
    sqlx::query("INSERT OR REPLACE INTO local_meta (key, value) VALUES ('purge_pending', '1')")
        .execute(c)
        .await?;
    Ok(())
}

pub(super) async fn redacted_ids<'e>(
    c: impl SqliteExecutor<'e>,
    target: RedactTarget,
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT entity_id FROM changes WHERE entity = ?1 AND op = 'redact' ORDER BY seq",
    )
    .bind(target.as_str())
    .fetch_all(c)
    .await?)
}

pub(super) async fn tombstoned(c: &SqlitePool, ids: &[Uuid]) -> Result<Vec<Uuid>, StorageError> {
    let mut out = Vec::new();
    for id in ids {
        let hit: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tombstones WHERE entity_id = ?1)")
                .bind(id)
                .fetch_one(c)
                .await?;
        if hit {
            out.push(*id);
        }
    }
    Ok(out)
}

pub(super) async fn purge_pending<'e>(c: impl SqliteExecutor<'e>) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM local_meta WHERE key = 'purge_pending')")
            .fetch_one(c)
            .await?,
    )
}

pub(super) async fn group_changes(
    c: &mut SqliteConnection,
    members: &[Uuid],
) -> Result<Vec<ChangeRecord>, StorageError> {
    let mut out = BTreeMap::new();
    for m in members {
        entity_changes(c, *m, &mut out).await?;
        let edge_ids = incident_edges(&mut *c, *m).await?;
        for e in edge_ids {
            entity_changes(c, e, &mut out).await?;
        }
    }
    Ok(out.into_values().collect())
}

pub(super) async fn is_tombstoned(
    c: &mut SqliteConnection,
    id: Uuid,
) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM tombstones WHERE entity_id = ?1)")
            .bind(id)
            .fetch_one(c)
            .await?,
    )
}

pub(super) async fn add_tombstone(c: &mut SqliteConnection, id: Uuid) -> Result<(), StorageError> {
    sqlx::query("INSERT OR IGNORE INTO tombstones (entity_id) VALUES (?1)")
        .bind(id)
        .execute(c)
        .await?;
    Ok(())
}

pub(super) async fn resolve_node(c: &mut SqliteConnection, id: Uuid) -> Result<Uuid, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce((SELECT survivor_id FROM node_redirects WHERE loser_id = ?1), ?1)",
    )
    .bind(id)
    .fetch_one(c)
    .await?)
}

pub(super) async fn node_exists(c: &mut SqliteConnection, id: Uuid) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1)")
            .bind(id)
            .fetch_one(c)
            .await?,
    )
}

pub(super) async fn node_key(
    c: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<NodeKey>, StorageError> {
    let row = sqlx::query("SELECT type, name_norm FROM nodes WHERE id = ?1")
        .bind(id)
        .fetch_optional(c)
        .await?;
    row.map(|r| {
        let node_type: NodeType = parse_col(&r, "type", "unknown node type")?;
        let norm = (node_type != NodeType::Self_).then(|| r.try_get("name_norm"));
        Ok(NodeKey {
            node_type,
            norm: norm.transpose()?,
        })
    })
    .transpose()
}

pub(super) async fn group_members(
    c: &mut SqliteConnection,
    key: &NodeKey,
) -> Result<Vec<Uuid>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT id FROM nodes WHERE type = ?1 AND (?2 IS NULL OR name_norm = ?2) \
         ORDER BY created_at, id",
    )
    .bind(key.node_type.as_str())
    .bind(&key.norm)
    .fetch_all(c)
    .await?)
}

pub(super) async fn set_survivor(
    c: &mut SqliteConnection,
    survivor: Uuid,
    members: &[Uuid],
    at_ms: i64,
) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM node_redirects WHERE loser_id = ?1")
        .bind(survivor)
        .execute(&mut *c)
        .await?;
    sqlx::query("UPDATE nodes SET deleted_at = NULL WHERE id = ?1")
        .bind(survivor)
        .execute(&mut *c)
        .await?;
    for loser in members.iter().filter(|m| **m != survivor) {
        sqlx::query(
            "INSERT INTO node_redirects (loser_id, survivor_id) VALUES (?1, ?2) \
             ON CONFLICT (loser_id) DO UPDATE SET survivor_id = excluded.survivor_id",
        )
        .bind(loser)
        .bind(survivor)
        .execute(&mut *c)
        .await?;
        sqlx::query(
            "UPDATE nodes SET deleted_at = coalesce(deleted_at, ?2), summary = NULL WHERE id = ?1",
        )
        .bind(loser)
        .bind(at_ms)
        .execute(&mut *c)
        .await?;
    }
    Ok(())
}

pub(super) async fn clear_group_state(
    c: &mut SqliteConnection,
    members: &[Uuid],
) -> Result<(), StorageError> {
    for m in members {
        sqlx::query("DELETE FROM node_aliases WHERE node_id = ?1")
            .bind(m)
            .execute(&mut *c)
            .await?;
        sqlx::query("DELETE FROM node_documents WHERE node_id = ?1")
            .bind(m)
            .execute(&mut *c)
            .await?;
        sqlx::query("DELETE FROM attachments WHERE owner_id = ?1 AND owner = 'node'")
            .bind(m)
            .execute(&mut *c)
            .await?;
        sqlx::query("DELETE FROM originals WHERE entity_id = ?1 AND entity = 'node'")
            .bind(m)
            .execute(&mut *c)
            .await?;
        sqlx::query("DELETE FROM stamps WHERE key = ?1")
            .bind(m)
            .execute(&mut *c)
            .await?;
        sqlx::query(
            "DELETE FROM originals WHERE entity = 'edge' \
             AND entity_id IN (SELECT id FROM edges WHERE src_id = ?1 OR dst_id = ?1)",
        )
        .bind(m)
        .execute(&mut *c)
        .await?;
        sqlx::query(
            "DELETE FROM stamps WHERE key IN (SELECT id FROM edges WHERE src_id = ?1 OR dst_id = ?1)",
        )
        .bind(m)
        .execute(&mut *c)
        .await?;
        sqlx::query("DELETE FROM edges WHERE src_id = ?1 OR dst_id = ?1")
            .bind(m)
            .execute(&mut *c)
            .await?;
        sqlx::query(
            "UPDATE nodes SET summary = NULL, thread_status = NULL, thread_stated_at = NULL \
             WHERE id = ?1",
        )
        .bind(m)
        .execute(&mut *c)
        .await?;
    }
    Ok(())
}

pub(super) async fn delete_node(c: &mut SqliteConnection, id: Uuid) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM node_redirects WHERE loser_id = ?1 OR survivor_id = ?1")
        .bind(id)
        .execute(&mut *c)
        .await?;
    clear_group_state(c, &[id]).await?;
    sqlx::query("DELETE FROM embeddings WHERE owner_id = ?1")
        .bind(id)
        .execute(&mut *c)
        .await?;
    sqlx::query("DELETE FROM nodes WHERE id = ?1")
        .bind(id)
        .execute(c)
        .await?;
    Ok(())
}

pub(super) async fn delete_document(
    c: &mut SqliteConnection,
    id: Uuid,
) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM node_documents WHERE document_id = ?1")
        .bind(id)
        .execute(&mut *c)
        .await?;
    sqlx::query("DELETE FROM attachments WHERE owner_id = ?1 AND owner = 'document'")
        .bind(id)
        .execute(&mut *c)
        .await?;
    sqlx::query("DELETE FROM originals WHERE entity_id = ?1 AND entity = 'document'")
        .bind(id)
        .execute(&mut *c)
        .await?;
    sqlx::query("DELETE FROM stamps WHERE key = ?1")
        .bind(id)
        .execute(&mut *c)
        .await?;
    sqlx::query("UPDATE edges SET source_doc_id = NULL WHERE source_doc_id = ?1")
        .bind(id)
        .execute(&mut *c)
        .await?;
    sqlx::query("DELETE FROM embeddings WHERE owner_id = ?1")
        .bind(id)
        .execute(&mut *c)
        .await?;
    sqlx::query("DELETE FROM documents WHERE id = ?1")
        .bind(id)
        .execute(c)
        .await?;
    Ok(())
}

pub(super) async fn upsert_alias(
    c: &mut SqliteConnection,
    node_id: Uuid,
    alias: &str,
    norm: &str,
    at_ms: i64,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO node_aliases (node_id, alias_norm, alias, created_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (node_id, alias_norm) DO UPDATE SET alias = min(alias, excluded.alias)",
    )
    .bind(node_id)
    .bind(norm)
    .bind(alias)
    .bind(at_ms)
    .execute(c)
    .await?;
    Ok(())
}

pub(super) async fn put_edge(
    c: &mut SqliteConnection,
    e: &NewEdge,
    replace_meta: bool,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT OR IGNORE INTO edges \
         (id, src_id, dst_id, type, note, source_doc_id, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
    )
    .bind(e.id)
    .bind(e.src)
    .bind(e.dst)
    .bind(&e.edge_type)
    .bind(&e.note)
    .bind(e.source_doc_id)
    .bind(e.at_ms)
    .execute(&mut *c)
    .await?;
    if replace_meta {
        sqlx::query("UPDATE edges SET created_at = ?2, source_doc_id = ?3 WHERE id = ?1")
            .bind(e.id)
            .bind(e.at_ms)
            .bind(e.source_doc_id)
            .execute(c)
            .await?;
    }
    Ok(())
}

pub(super) async fn put_document(
    c: &mut SqliteConnection,
    d: &NewDocument,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO documents \
         (id, handle, kind, author, client, lang, text, text_hash, occurred_at, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
         ON CONFLICT (id) DO UPDATE SET kind = excluded.kind, author = excluded.author, \
         client = excluded.client, lang = excluded.lang, occurred_at = excluded.occurred_at, \
         created_at = excluded.created_at",
    )
    .bind(d.id)
    .bind(&d.handle_key)
    .bind(d.kind.as_str())
    .bind(d.author.as_str())
    .bind(&d.client)
    .bind(d.lang.as_str())
    .bind(&d.text)
    .bind(&d.text_hash)
    .bind(&d.occurred_at)
    .bind(d.at_ms)
    .execute(c)
    .await?;
    Ok(())
}

pub(super) async fn put_original(
    c: &mut SqliteConnection,
    o: &NewOriginal,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO originals (entity_id, field, entity, lang, text, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT (entity_id, field) DO UPDATE SET entity = excluded.entity, \
         lang = excluded.lang, text = excluded.text, created_at = excluded.created_at",
    )
    .bind(o.entity_id)
    .bind(o.field.as_str())
    .bind(o.entity.as_str())
    .bind(o.lang.as_str())
    .bind(&o.text)
    .bind(o.at_ms)
    .execute(c)
    .await?;
    Ok(())
}

pub(super) async fn put_blob(c: &mut SqliteConnection, b: &NewBlob) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO blobs (sha256, mime, size, created_at) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (sha256) DO UPDATE SET mime = excluded.mime, size = excluded.size, \
         created_at = excluded.created_at",
    )
    .bind(&b.sha256)
    .bind(&b.mime)
    .bind(b.size)
    .bind(b.at_ms)
    .execute(c)
    .await?;
    Ok(())
}

pub(super) async fn upsert_attachment(
    c: &mut SqliteConnection,
    a: &NewAttachment,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO attachments (owner_id, blob_sha256, owner, caption, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT (owner_id, blob_sha256) DO UPDATE SET \
         caption = coalesce(min(caption, excluded.caption), caption, excluded.caption), \
         created_at = min(created_at, excluded.created_at)",
    )
    .bind(a.owner_id)
    .bind(&a.blob_sha256)
    .bind(a.owner.as_str())
    .bind(&a.caption)
    .bind(a.at_ms)
    .execute(c)
    .await?;
    Ok(())
}

pub(super) async fn put_conversation(
    c: &mut SqliteConnection,
    v: &NewConversation,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO conversations (id, client, external_id, title, text, project, \
         started_at, ended_at, msg_count, raw_sha256, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
         ON CONFLICT (id) DO UPDATE SET client = excluded.client, \
         external_id = excluded.external_id, title = excluded.title, text = excluded.text, \
         project = excluded.project, started_at = excluded.started_at, \
         ended_at = excluded.ended_at, msg_count = excluded.msg_count, \
         raw_sha256 = excluded.raw_sha256, created_at = excluded.created_at",
    )
    .bind(v.id)
    .bind(&v.client)
    .bind(&v.external_id)
    .bind(&v.title)
    .bind(&v.text)
    .bind(&v.project)
    .bind(v.started_at)
    .bind(v.ended_at)
    .bind(v.msg_count)
    .bind(&v.raw_sha256)
    .bind(v.at_ms)
    .execute(c)
    .await?;
    Ok(())
}

pub(super) async fn conversations_by_external_prefix<'e>(
    e: impl SqliteExecutor<'e>,
    prefix: &str,
) -> Result<Vec<ConversationRef>, StorageError> {
    let rows = sqlx::query(
        "SELECT id, client, external_id, title, started_at, msg_count FROM conversations \
         WHERE substr(external_id, 1, length(?1)) = ?1 \
         ORDER BY external_id, client LIMIT 6",
    )
    .bind(prefix)
    .fetch_all(e)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(ConversationRef {
                id: uuid_col(r, "id")?,
                client: r.try_get("client")?,
                external_id: r.try_get("external_id")?,
                title: r.try_get("title")?,
                started_at: r.try_get("started_at")?,
                msg_count: r.try_get("msg_count")?,
            })
        })
        .collect()
}

pub(super) async fn conversation_blobs(
    c: &mut SqliteConnection,
    id: Uuid,
) -> Result<Vec<String>, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT json_extract(payload, '$.raw_sha256') FROM changes \
         WHERE entity = 'conversation' AND op = 'set' AND entity_id = ?1 \
         AND payload <> 'null' AND json_extract(payload, '$.raw_sha256') IS NOT NULL",
    )
    .bind(id)
    .fetch_all(c)
    .await?)
}

pub(super) async fn delete_conversation(
    c: &mut SqliteConnection,
    id: Uuid,
) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM stamps WHERE key = ?1")
        .bind(id)
        .execute(&mut *c)
        .await?;
    sqlx::query("DELETE FROM conversations WHERE id = ?1")
        .bind(id)
        .execute(c)
        .await?;
    Ok(())
}
