use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use super::{NODES_BY_PREFIX, apply, node_ref, persona, prefix_range, thread_statement};
use crate::domain::change::NodeMerge;
use crate::domain::{
    ChangeRecord, NodeType, PersonaSection, Stamp, StampField, StampRule, ThreadStatement,
};
use crate::storage::{
    EdgeOrigin, MemberRow, NewAttachment, NewBlob, NewConversation, NewDocument, NewEdge, NewNode,
    NewOriginal, NodeKey, NodeRef, PersonaRow, StorageError, TableCounts, WriteTx,
};

const PREFIX_LIMIT: i64 = 6;

pub struct SqliteWriteTx {
    tx: Transaction<'static, Sqlite>,
    generation: Arc<AtomicU64>,
}

impl SqliteWriteTx {
    pub(super) fn new(tx: Transaction<'static, Sqlite>, generation: Arc<AtomicU64>) -> Self {
        Self { tx, generation }
    }
}

#[async_trait]
impl WriteTx for SqliteWriteTx {
    async fn nodes_by_prefix(&mut self, prefix: &str) -> Result<Vec<NodeRef>, StorageError> {
        let (lo, hi) = prefix_range(prefix);
        let rows = sqlx::query(NODES_BY_PREFIX)
            .bind(lo)
            .bind(hi)
            .bind(PREFIX_LIMIT)
            .fetch_all(&mut *self.tx)
            .await?;
        rows.iter().map(node_ref).collect()
    }

    async fn self_node(&mut self) -> Result<Option<NodeRef>, StorageError> {
        let row = sqlx::query(
            "SELECT id, handle, type, name FROM nodes \
             WHERE type = 'Self' AND deleted_at IS NULL ORDER BY id LIMIT 1",
        )
        .fetch_optional(&mut *self.tx)
        .await?;
        row.as_ref().map(node_ref).transpose()
    }

    async fn find_by_norm(
        &mut self,
        t: NodeType,
        norm: &str,
    ) -> Result<Option<NodeRef>, StorageError> {
        let by_name = sqlx::query(
            "SELECT id, handle, type, name FROM nodes \
             WHERE type = ?1 AND name_norm = ?2 AND deleted_at IS NULL ORDER BY id LIMIT 1",
        )
        .bind(t.as_str())
        .bind(norm)
        .fetch_optional(&mut *self.tx)
        .await?;
        if let Some(row) = by_name {
            return node_ref(&row).map(Some);
        }
        let by_alias = sqlx::query(
            "SELECT n.id, n.handle, n.type, n.name FROM node_aliases a \
             JOIN nodes n ON n.id = a.node_id \
             WHERE n.type = ?1 AND a.alias_norm = ?2 AND n.deleted_at IS NULL \
             ORDER BY n.id LIMIT 1",
        )
        .bind(t.as_str())
        .bind(norm)
        .fetch_optional(&mut *self.tx)
        .await?;
        by_alias.as_ref().map(node_ref).transpose()
    }

    async fn node_summary(&mut self, id: Uuid) -> Result<Option<String>, StorageError> {
        let summary: Option<Option<String>> =
            sqlx::query_scalar("SELECT summary FROM nodes WHERE id = ?1")
                .bind(id)
                .fetch_optional(&mut *self.tx)
                .await?;
        Ok(summary.flatten())
    }

    async fn alias_norms(&mut self, node_id: Uuid) -> Result<Vec<String>, StorageError> {
        Ok(
            sqlx::query_scalar("SELECT alias_norm FROM node_aliases WHERE node_id = ?1")
                .bind(node_id)
                .fetch_all(&mut *self.tx)
                .await?,
        )
    }

    async fn insert_node(&mut self, n: &NewNode) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO nodes (id, handle, type, name, name_norm, summary, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        )
        .bind(n.id)
        .bind(&n.handle_key)
        .bind(n.node_type.as_str())
        .bind(&n.name)
        .bind(&n.name_norm)
        .bind(&n.summary)
        .bind(n.at_ms)
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    async fn set_node_name(
        &mut self,
        id: Uuid,
        name: &str,
        norm: &str,
        at_ms: i64,
    ) -> Result<(), StorageError> {
        sqlx::query("UPDATE nodes SET name = ?2, name_norm = ?3, updated_at = ?4 WHERE id = ?1")
            .bind(id)
            .bind(name)
            .bind(norm)
            .bind(at_ms)
            .execute(&mut *self.tx)
            .await?;
        Ok(())
    }

    async fn set_node_summary(
        &mut self,
        id: Uuid,
        summary: &str,
        at_ms: i64,
    ) -> Result<(), StorageError> {
        sqlx::query("UPDATE nodes SET summary = ?2, updated_at = ?3 WHERE id = ?1")
            .bind(id)
            .bind(summary)
            .bind(at_ms)
            .execute(&mut *self.tx)
            .await?;
        Ok(())
    }

    async fn thread_statement(
        &mut self,
        id: Uuid,
    ) -> Result<Option<ThreadStatement>, StorageError> {
        let row = sqlx::query("SELECT thread_status, thread_stated_at FROM nodes WHERE id = ?1")
            .bind(id)
            .fetch_optional(&mut *self.tx)
            .await?;
        Ok(row.as_ref().map(thread_statement).transpose()?.flatten())
    }

    async fn set_thread_statement(
        &mut self,
        id: Uuid,
        statement: ThreadStatement,
    ) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE nodes SET thread_status = ?2, thread_stated_at = ?3, updated_at = ?3 \
             WHERE id = ?1",
        )
        .bind(id)
        .bind(statement.status.as_str())
        .bind(statement.at_ms)
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    async fn insert_alias(
        &mut self,
        node_id: Uuid,
        alias: &str,
        norm: &str,
        at_ms: i64,
    ) -> Result<bool, StorageError> {
        let done = sqlx::query(
            "INSERT OR IGNORE INTO node_aliases (node_id, alias_norm, alias, created_at) \
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(node_id)
        .bind(norm)
        .bind(alias)
        .bind(at_ms)
        .execute(&mut *self.tx)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn document_exists(&mut self, id: Uuid) -> Result<bool, StorageError> {
        let found: Option<i64> = sqlx::query_scalar("SELECT 1 FROM documents WHERE id = ?1")
            .bind(id)
            .fetch_optional(&mut *self.tx)
            .await?;
        Ok(found.is_some())
    }

    async fn insert_document(&mut self, d: &NewDocument) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO documents \
             (id, handle, kind, author, client, lang, text, text_hash, occurred_at, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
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
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    async fn link_node_document(
        &mut self,
        node_id: Uuid,
        doc_id: Uuid,
        at_ms: i64,
    ) -> Result<bool, StorageError> {
        let done = sqlx::query(
            "INSERT OR IGNORE INTO node_documents (node_id, document_id, created_at) \
             VALUES (?1, ?2, ?3)",
        )
        .bind(node_id)
        .bind(doc_id)
        .bind(at_ms)
        .execute(&mut *self.tx)
        .await?;
        Ok(done.rows_affected() > 0)
    }

    async fn edge_note(&mut self, id: Uuid) -> Result<Option<Option<String>>, StorageError> {
        Ok(sqlx::query_scalar("SELECT note FROM edges WHERE id = ?1")
            .bind(id)
            .fetch_optional(&mut *self.tx)
            .await?)
    }

    async fn insert_edge(&mut self, e: &NewEdge) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO edges (id, src_id, dst_id, type, note, source_doc_id, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        )
        .bind(e.id)
        .bind(e.src)
        .bind(e.dst)
        .bind(&e.edge_type)
        .bind(&e.note)
        .bind(e.source_doc_id)
        .bind(e.at_ms)
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    async fn set_edge_note(
        &mut self,
        id: Uuid,
        note: &str,
        at_ms: i64,
    ) -> Result<(), StorageError> {
        sqlx::query("UPDATE edges SET note = ?2, updated_at = ?3 WHERE id = ?1")
            .bind(id)
            .bind(note)
            .bind(at_ms)
            .execute(&mut *self.tx)
            .await?;
        Ok(())
    }

    async fn persona_row(&mut self, s: PersonaSection) -> Result<Option<PersonaRow>, StorageError> {
        persona::get(&mut *self.tx, s).await
    }

    async fn put_persona(&mut self, row: &PersonaRow) -> Result<(), StorageError> {
        persona::put(&mut *self.tx, row).await
    }

    async fn insert_original(&mut self, o: &NewOriginal) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO originals (entity_id, field, entity, lang, text, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(o.entity_id)
        .bind(o.field.as_str())
        .bind(o.entity.as_str())
        .bind(o.lang.as_str())
        .bind(&o.text)
        .bind(o.at_ms)
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    async fn insert_blob(&mut self, b: &NewBlob) -> Result<(), StorageError> {
        sqlx::query("INSERT INTO blobs (sha256, mime, size, created_at) VALUES (?1, ?2, ?3, ?4)")
            .bind(&b.sha256)
            .bind(&b.mime)
            .bind(b.size)
            .bind(b.at_ms)
            .execute(&mut *self.tx)
            .await?;
        Ok(())
    }

    async fn insert_attachment(&mut self, a: &NewAttachment) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO attachments (owner_id, blob_sha256, owner, caption, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .bind(a.owner_id)
        .bind(&a.blob_sha256)
        .bind(a.owner.as_str())
        .bind(&a.caption)
        .bind(a.at_ms)
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    async fn insert_conversation(&mut self, c: &NewConversation) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO conversations (id, client, external_id, title, text, project, \
             started_at, ended_at, msg_count, raw_sha256, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )
        .bind(c.id)
        .bind(&c.client)
        .bind(&c.external_id)
        .bind(&c.title)
        .bind(&c.text)
        .bind(&c.project)
        .bind(c.started_at)
        .bind(c.ended_at)
        .bind(c.msg_count)
        .bind(&c.raw_sha256)
        .bind(c.at_ms)
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    async fn change_exists(&mut self, entity_id: Uuid) -> Result<bool, StorageError> {
        Ok(
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM changes WHERE entity_id = ?1)")
                .bind(entity_id)
                .fetch_one(&mut *self.tx)
                .await?,
        )
    }

    async fn table_counts(&mut self) -> Result<TableCounts, StorageError> {
        let r: (i64, i64, i64, i64, i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM nodes), (SELECT count(*) FROM node_aliases), \
             (SELECT count(*) FROM edges), (SELECT count(*) FROM documents), \
             (SELECT count(*) FROM node_documents), (SELECT count(*) FROM originals), \
             (SELECT count(*) FROM persona), (SELECT count(*) FROM conversations), \
             (SELECT count(*) FROM blobs), (SELECT count(*) FROM attachments), \
             (SELECT count(*) FROM changes)",
        )
        .fetch_one(&mut *self.tx)
        .await?;
        Ok(TableCounts {
            nodes: r.0 as u64,
            node_aliases: r.1 as u64,
            edges: r.2 as u64,
            documents: r.3 as u64,
            node_documents: r.4 as u64,
            originals: r.5 as u64,
            persona: r.6 as u64,
            conversations: r.7 as u64,
            blobs: r.8 as u64,
            attachments: r.9 as u64,
            changes: r.10 as u64,
        })
    }

    async fn append_change(&mut self, c: &ChangeRecord) -> Result<(), StorageError> {
        sqlx::query(
            "INSERT INTO changes (change_id, device_id, hlc, entity, entity_id, op, payload) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(c.change_id)
        .bind(&c.device_id)
        .bind(c.hlc.encode())
        .bind(c.change.entity())
        .bind(c.change.entity_id())
        .bind(c.change.op())
        .bind(c.change.payload_json()?)
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    async fn append_applied(
        &mut self,
        c: &ChangeRecord,
        scrub: bool,
    ) -> Result<bool, StorageError> {
        apply::append_applied(&mut self.tx, c, scrub).await
    }

    async fn scrub_changes(&mut self, entity_id: Uuid) -> Result<u64, StorageError> {
        apply::scrub_changes(&mut self.tx, entity_id).await
    }

    async fn edge_origin(&mut self, edge_id: Uuid) -> Result<Option<EdgeOrigin>, StorageError> {
        apply::edge_origin(&mut self.tx, edge_id).await
    }

    async fn group_changes(&mut self, members: &[Uuid]) -> Result<Vec<ChangeRecord>, StorageError> {
        apply::group_changes(&mut self.tx, members).await
    }

    async fn merge_links(&mut self) -> Result<Vec<(Uuid, Uuid)>, StorageError> {
        let rows: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT entity_id, payload FROM changes \
             WHERE entity = 'node' AND op = 'merge' AND payload <> 'null'",
        )
        .fetch_all(&mut *self.tx)
        .await?;
        rows.into_iter()
            .map(|(loser, payload)| {
                let merge: NodeMerge = serde_json::from_str(&payload)?;
                Ok((loser, merge.survivor_id))
            })
            .collect()
    }

    async fn member_rows(&mut self, ids: &[Uuid]) -> Result<Vec<MemberRow>, StorageError> {
        let mut out: Vec<(i64, MemberRow)> = Vec::new();
        for id in ids {
            let found: Option<(String, i64)> =
                sqlx::query_as("SELECT name, created_at FROM nodes WHERE id = ?1")
                    .bind(id)
                    .fetch_optional(&mut *self.tx)
                    .await?;
            if let Some((name, created_at)) = found {
                out.push((created_at, MemberRow { id: *id, name }));
            }
        }
        out.sort_by_key(|(created_at, row)| (*created_at, row.id));
        Ok(out.into_iter().map(|(_, row)| row).collect())
    }

    async fn claim(
        &mut self,
        key: Uuid,
        f: StampField,
        s: &Stamp,
        r: StampRule,
    ) -> Result<bool, StorageError> {
        apply::claim(&mut self.tx, key, f, s, r).await
    }

    async fn is_tombstoned(&mut self, id: Uuid) -> Result<bool, StorageError> {
        apply::is_tombstoned(&mut self.tx, id).await
    }

    async fn add_tombstone(&mut self, id: Uuid) -> Result<(), StorageError> {
        apply::add_tombstone(&mut self.tx, id).await
    }

    async fn resolve_node(&mut self, id: Uuid) -> Result<Uuid, StorageError> {
        apply::resolve_node(&mut self.tx, id).await
    }

    async fn node_exists(&mut self, id: Uuid) -> Result<bool, StorageError> {
        apply::node_exists(&mut self.tx, id).await
    }

    async fn node_key(&mut self, id: Uuid) -> Result<Option<NodeKey>, StorageError> {
        apply::node_key(&mut self.tx, id).await
    }

    async fn group_members(&mut self, key: &NodeKey) -> Result<Vec<Uuid>, StorageError> {
        apply::group_members(&mut self.tx, key).await
    }

    async fn set_survivor(
        &mut self,
        survivor: Uuid,
        members: &[Uuid],
        at_ms: i64,
    ) -> Result<(), StorageError> {
        apply::set_survivor(&mut self.tx, survivor, members, at_ms).await
    }

    async fn clear_group_state(&mut self, members: &[Uuid]) -> Result<(), StorageError> {
        apply::clear_group_state(&mut self.tx, members).await
    }

    async fn delete_node(&mut self, id: Uuid) -> Result<(), StorageError> {
        apply::delete_node(&mut self.tx, id).await
    }

    async fn delete_document(&mut self, id: Uuid) -> Result<(), StorageError> {
        apply::delete_document(&mut self.tx, id).await
    }

    async fn incident_edges(&mut self, node: Uuid) -> Result<Vec<Uuid>, StorageError> {
        apply::incident_edges(&mut self.tx, node).await
    }

    async fn attachment_blobs(&mut self, owner: Uuid) -> Result<Vec<String>, StorageError> {
        apply::attachment_blobs(&mut self.tx, owner).await
    }

    async fn conversation_blobs(&mut self, id: Uuid) -> Result<Vec<String>, StorageError> {
        apply::conversation_blobs(&mut self.tx, id).await
    }

    async fn delete_conversation(&mut self, id: Uuid) -> Result<(), StorageError> {
        apply::delete_conversation(&mut self.tx, id).await
    }

    async fn kill_blob(&mut self, sha256: &str) -> Result<(), StorageError> {
        apply::kill_blob(&mut self.tx, sha256).await
    }

    async fn request_purge(&mut self) -> Result<(), StorageError> {
        apply::request_purge(&mut self.tx).await
    }

    async fn upsert_alias(
        &mut self,
        node_id: Uuid,
        alias: &str,
        norm: &str,
        at_ms: i64,
    ) -> Result<(), StorageError> {
        apply::upsert_alias(&mut self.tx, node_id, alias, norm, at_ms).await
    }

    async fn put_edge(&mut self, e: &NewEdge, replace_meta: bool) -> Result<(), StorageError> {
        apply::put_edge(&mut self.tx, e, replace_meta).await
    }

    async fn put_document(&mut self, d: &NewDocument) -> Result<(), StorageError> {
        apply::put_document(&mut self.tx, d).await
    }

    async fn put_original(&mut self, o: &NewOriginal) -> Result<(), StorageError> {
        apply::put_original(&mut self.tx, o).await
    }

    async fn put_blob(&mut self, b: &NewBlob) -> Result<(), StorageError> {
        apply::put_blob(&mut self.tx, b).await
    }

    async fn upsert_attachment(&mut self, a: &NewAttachment) -> Result<(), StorageError> {
        apply::upsert_attachment(&mut self.tx, a).await
    }

    async fn put_conversation(&mut self, c: &NewConversation) -> Result<(), StorageError> {
        apply::put_conversation(&mut self.tx, c).await
    }

    async fn set_pull_cursor(&mut self, cursor: i64) -> Result<(), StorageError> {
        apply::set_pull_cursor(&mut self.tx, cursor).await
    }

    async fn commit(self: Box<Self>) -> Result<(), StorageError> {
        self.tx.commit().await?;
        self.generation.fetch_add(1, Ordering::Release);
        Ok(())
    }
}
