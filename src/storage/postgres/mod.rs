use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgRow};
use sqlx::{ConnectOptions, Connection, PgConnection, PgPool, Postgres, Row, Transaction};
use tokio::sync::Mutex;
use uuid::Uuid;

use super::{
    ActivityFacetRows, ActivityFilter, BriefRows, ConversationRef, ConversationRow, DateSort,
    DictionaryRow, DocLine, DocListFilter, DocListRow, DocRef, DocumentRow, EdgeDir, EdgeRow,
    EmbedSources, GraphRows, HistoryKey, ListRows, LoggedChange, NodeCardRows, NodeHistoryRows,
    NodeListFilter, NodeListRow, NodeRef, NodeSort, OriginalText, OwnerVectors, PageAt, PeriodRow,
    PersonaRow, PersonaVersion, Purge, RelationRow, SnapshotRows, Storage, StorageError,
    SuggestRow, TimelineRow, WriteTx, sqlite::CLOUD_DEVICE_ID,
};
use crate::domain::handle::{render, shortest_unique_len};
use crate::domain::{
    Author, DocKind, HandleKind, Hlc, LangTag, NodeType, PersonaSection, RedactTarget,
    ThreadStatement,
};

mod activity;
mod apply;
mod auth;
mod detail;
mod dictionary;
mod embeddings;
mod graph;
mod library;
mod persona;
mod recall;
mod timeline;
mod write;

use write::PgWriteTx;

const PURGE_VACUUM: &str = "VACUUM (FULL) changes, nodes, node_aliases, documents, \
     node_documents, edges, originals, attachments, blobs, conversations, embeddings, stamps, \
     node_fts, doc_fts";

const WRITE_LOCK_KEY: i64 = 0x4849_5050_4f57_5254;

pub struct PgStorage {
    pool: PgPool,
    device_id: String,
    lock_key: i64,
    generation: Arc<AtomicU64>,
    process_lock: Mutex<Option<PgConnection>>,
}

impl PgStorage {
    pub async fn connect(opts: PgConnectOptions) -> Result<Self, StorageError> {
        Self::connect_with(opts, WRITE_LOCK_KEY).await
    }

    pub async fn connect_with(opts: PgConnectOptions, lock_key: i64) -> Result<Self, StorageError> {
        let label = format!(
            "postgres://***@{}:{}/{}",
            opts.get_host(),
            opts.get_port(),
            opts.get_database().unwrap_or_default()
        );
        let opts = opts.disable_statement_logging();
        let mut process_lock = opts.connect().await?;
        // The two-integer lock namespace is disjoint from single-bigint write locks.
        let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1, $2)")
            .bind((lock_key >> 32) as i32)
            .bind(lock_key as i32)
            .fetch_one(&mut process_lock)
            .await?;
        if !acquired {
            return Err(StorageError::PostgresLocked { label });
        }

        let pool = PgPoolOptions::new()
            .max_connections(8)
            .connect_with(opts)
            .await?;
        sqlx::migrate!("./src/storage/postgres/migrations")
            .run(&pool)
            .await?;
        sqlx::query(
            "INSERT INTO local_meta (key, value) VALUES ('device_id', $1) ON CONFLICT DO NOTHING",
        )
        .bind(CLOUD_DEVICE_ID)
        .execute(&pool)
        .await?;
        let device_id: String =
            sqlx::query_scalar("SELECT value FROM local_meta WHERE key = 'device_id'")
                .fetch_one(&pool)
                .await?;
        if device_id != CLOUD_DEVICE_ID {
            return Err(StorageError::PostgresRoleMismatch { label });
        }
        Ok(Self {
            pool,
            device_id,
            lock_key,
            generation: Arc::new(AtomicU64::new(0)),
            process_lock: Mutex::new(Some(process_lock)),
        })
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub async fn close(&self) -> Result<(), StorageError> {
        self.pool.close().await;
        let mut guard = self.process_lock.lock().await;
        if let Some(mut connection) = guard.take() {
            sqlx::query("SELECT pg_advisory_unlock_all()")
                .execute(&mut connection)
                .await?;
            connection.close().await?;
        }
        Ok(())
    }

    async fn begin_locked(&self) -> Result<Transaction<'static, Postgres>, StorageError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(self.lock_key)
            .execute(&mut *tx)
            .await?;
        Ok(tx)
    }
}

async fn begin_snapshot(pool: &PgPool) -> Result<Transaction<'static, Postgres>, StorageError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

const PREFIX_LIMIT: i64 = 6;

pub(super) const NODES_BY_PREFIX: &str = "SELECT DISTINCT s.id, s.handle, s.type, s.name FROM nodes n \
     LEFT JOIN node_redirects r ON r.loser_id = n.id \
     JOIN nodes s ON s.id = coalesce(r.survivor_id, n.id) \
     WHERE n.handle >= $1 AND n.handle < $2 AND s.deleted_at IS NULL ORDER BY s.handle LIMIT $3";

macro_rules! doc_ref_select {
    ($tail:literal) => {
        concat!(
            "SELECT id, handle, kind, COALESCE(occurred_at, \
             to_char(to_timestamp(created_at / 1000.0) AT TIME ZONE 'UTC', 'YYYY-MM-DD')) AS date_label \
             FROM documents ",
            $tail
        )
    };
}

pub(super) fn uuid_col(row: &PgRow, col: &str) -> Result<Uuid, StorageError> {
    Ok(row.try_get::<Uuid, _>(col)?)
}

fn parse_col<T: FromStr>(row: &PgRow, col: &str, what: &'static str) -> Result<T, StorageError> {
    row.try_get::<String, _>(col)?
        .parse()
        .map_err(|_| StorageError::Corrupt(what))
}

pub(super) fn thread_statement(row: &PgRow) -> Result<Option<ThreadStatement>, StorageError> {
    let Some(status) = row.try_get::<Option<String>, _>("thread_status")? else {
        return Ok(None);
    };
    Ok(Some(ThreadStatement {
        status: status
            .parse()
            .map_err(|_| StorageError::Corrupt("unknown thread status"))?,
        at_ms: row.try_get("thread_stated_at")?,
    }))
}

pub(super) fn node_ref(row: &PgRow) -> Result<NodeRef, StorageError> {
    Ok(NodeRef {
        id: uuid_col(row, "id")?,
        handle_key: row.try_get("handle")?,
        node_type: parse_col::<NodeType>(row, "type", "unknown node type")?,
        name: row.try_get("name")?,
    })
}

fn doc_ref(row: &PgRow) -> Result<DocRef, StorageError> {
    Ok(DocRef {
        id: uuid_col(row, "id")?,
        handle_key: row.try_get("handle")?,
        kind: parse_col::<DocKind>(row, "kind", "unknown document kind")?,
        date_label: row.try_get("date_label")?,
    })
}

pub(super) fn document_row(r: &PgRow) -> Result<DocumentRow, StorageError> {
    Ok(DocumentRow {
        doc: doc_ref(r)?,
        author: parse_col::<Author>(r, "author", "unknown author")?,
        client: r.try_get("client")?,
        lang: LangTag::new(&r.try_get::<String, _>("lang")?)
            .map_err(|_| StorageError::Corrupt("bad lang tag"))?,
        text: r.try_get("text")?,
        text_hash: r.try_get("text_hash")?,
        occurred_at: r.try_get("occurred_at")?,
        created_at: r.try_get("created_at")?,
    })
}

pub(super) fn prefix_range(prefix: &str) -> (String, String) {
    (prefix.to_owned(), format!("{prefix}\u{10ffff}"))
}

impl PgStorage {
    async fn edges_of(&self, id: Uuid, dir: EdgeDir) -> Result<Vec<EdgeRow>, StorageError> {
        let sql = match dir {
            EdgeDir::Out => {
                "SELECT e.type AS edge_type, e.note, n.id, n.handle, n.type, n.name FROM edges e \
                 JOIN nodes n ON n.id = e.dst_id \
                 WHERE e.src_id = $1 AND e.deleted_at IS NULL AND n.deleted_at IS NULL \
                 ORDER BY e.created_at, e.id"
            }
            EdgeDir::In => {
                "SELECT e.type AS edge_type, e.note, n.id, n.handle, n.type, n.name FROM edges e \
                 JOIN nodes n ON n.id = e.src_id \
                 WHERE e.dst_id = $1 AND e.deleted_at IS NULL AND n.deleted_at IS NULL \
                 ORDER BY e.created_at, e.id"
            }
        };
        let rows = sqlx::query(sql).bind(id).fetch_all(&self.pool).await?;
        rows.iter()
            .map(|r| {
                Ok(EdgeRow {
                    dir,
                    edge_type: r.try_get("edge_type")?,
                    note: r.try_get("note")?,
                    other: node_ref(r)?,
                })
            })
            .collect()
    }
}

#[async_trait]
impl Storage for PgStorage {
    fn device_id(&self) -> &str {
        &self.device_id
    }

    async fn last_hlc(&self) -> Result<Option<Hlc>, StorageError> {
        let max: Option<String> = sqlx::query_scalar("SELECT max(hlc) FROM changes")
            .fetch_one(&self.pool)
            .await?;
        max.map(|s| Hlc::parse(&s).map_err(|_| StorageError::Corrupt("bad hlc in changes")))
            .transpose()
    }

    async fn begin_write(&self) -> Result<Box<dyn WriteTx>, StorageError> {
        let tx = self.begin_locked().await?;
        Ok(Box::new(PgWriteTx::new(tx, self.generation.clone())))
    }

    async fn nodes_by_prefix(&self, prefix: &str) -> Result<Vec<NodeRef>, StorageError> {
        let (lo, hi) = prefix_range(prefix);
        let rows = sqlx::query(NODES_BY_PREFIX)
            .bind(lo)
            .bind(hi)
            .bind(PREFIX_LIMIT)
            .fetch_all(&self.pool)
            .await?;
        rows.iter().map(node_ref).collect()
    }

    async fn documents_by_prefix(&self, prefix: &str) -> Result<Vec<DocRef>, StorageError> {
        let (lo, hi) = prefix_range(prefix);
        let rows = sqlx::query(doc_ref_select!(
            "WHERE handle >= $1 AND handle < $2 AND deleted_at IS NULL ORDER BY handle LIMIT $3"
        ))
        .bind(lo)
        .bind(hi)
        .bind(PREFIX_LIMIT)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(doc_ref).collect()
    }

    async fn node_card(&self, id: Uuid) -> Result<Option<NodeCardRows>, StorageError> {
        let Some(row) = sqlx::query(
            "SELECT id, handle, type, name, summary, thread_status, thread_stated_at \
             FROM nodes WHERE id = $1 AND deleted_at IS NULL",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(None);
        };
        let aliases = sqlx::query_scalar(
            "SELECT alias FROM node_aliases WHERE node_id = $1 ORDER BY alias_norm",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let mut edges = self.edges_of(id, EdgeDir::Out).await?;
        edges.extend(self.edges_of(id, EdgeDir::In).await?);
        let doc_rows = sqlx::query(
            "SELECT d.id, d.handle, d.kind, \
             COALESCE(d.occurred_at, to_char(to_timestamp(d.created_at / 1000.0) AT TIME ZONE 'UTC', 'YYYY-MM-DD')) AS date_label, \
             substr(d.text, 1, strpos(d.text || chr(10), chr(10)) - 1) AS first_line \
             FROM node_documents nd JOIN documents d ON d.id = nd.document_id \
             WHERE nd.node_id = $1 AND nd.deleted_at IS NULL AND d.deleted_at IS NULL \
             ORDER BY d.created_at DESC, d.id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let docs = doc_rows
            .iter()
            .map(|r| {
                Ok(DocLine {
                    doc: doc_ref(r)?,
                    first_line: r.try_get("first_line")?,
                })
            })
            .collect::<Result<_, StorageError>>()?;
        Ok(Some(NodeCardRows {
            node: node_ref(&row)?,
            summary: row.try_get("summary")?,
            statement: thread_statement(&row)?,
            aliases,
            edges,
            docs,
        }))
    }

    async fn document(&self, id: Uuid) -> Result<Option<DocumentRow>, StorageError> {
        let row = sqlx::query(
            "SELECT id, handle, kind, author, client, lang, text, text_hash, occurred_at, created_at, \
             COALESCE(occurred_at, to_char(to_timestamp(created_at / 1000.0) AT TIME ZONE 'UTC', 'YYYY-MM-DD')) AS date_label \
             FROM documents WHERE id = $1 AND deleted_at IS NULL"
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(document_row).transpose()
    }

    async fn document_nodes(&self, id: Uuid) -> Result<Vec<NodeRef>, StorageError> {
        let rows = sqlx::query(
            "SELECT n.id, n.handle, n.type, n.name FROM node_documents nd \
             JOIN nodes n ON n.id = nd.node_id \
             WHERE nd.document_id = $1 AND nd.deleted_at IS NULL AND n.deleted_at IS NULL \
             ORDER BY n.name_norm, n.id",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(node_ref).collect()
    }

    async fn shortest_handles(
        &self,
        kind: HandleKind,
        keys: &[String],
    ) -> Result<Vec<String>, StorageError> {
        let (prev_sql, next_sql) = match kind {
            HandleKind::Node => (
                "SELECT max(handle) FROM nodes WHERE handle < $1",
                "SELECT min(handle) FROM nodes WHERE handle > $1",
            ),
            HandleKind::Document => (
                "SELECT max(handle) FROM documents WHERE handle < $1",
                "SELECT min(handle) FROM documents WHERE handle > $1",
            ),
        };
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            let prev: Option<String> = sqlx::query_scalar(prev_sql)
                .bind(key)
                .fetch_one(&self.pool)
                .await?;
            let next: Option<String> = sqlx::query_scalar(next_sql)
                .bind(key)
                .fetch_one(&self.pool)
                .await?;
            let len = shortest_unique_len(key, prev.as_deref(), next.as_deref());
            out.push(render(kind, key, len));
        }
        Ok(out)
    }

    async fn quick_check(&self) -> Result<bool, StorageError> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(true)
    }

    fn commit_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    async fn recall_snapshot(&self) -> Result<SnapshotRows, StorageError> {
        recall::snapshot(&self.pool).await
    }

    async fn graph_rows(&self) -> Result<GraphRows, StorageError> {
        graph::graph_rows(&self.pool).await
    }

    async fn fts_nodes(&self, terms: &[String], limit: u32) -> Result<Vec<Uuid>, StorageError> {
        recall::fts_nodes(&self.pool, terms, limit).await
    }

    async fn fts_documents(&self, terms: &[String], limit: u32) -> Result<Vec<Uuid>, StorageError> {
        recall::fts_documents(&self.pool, terms, limit).await
    }

    async fn embed_sources(&self) -> Result<EmbedSources, StorageError> {
        embeddings::sources(&self.pool).await
    }

    async fn load_embeddings(
        &self,
        index_version: &str,
    ) -> Result<Vec<OwnerVectors>, StorageError> {
        embeddings::load(&self.pool, index_version).await
    }

    async fn put_embeddings(
        &self,
        index_version: &str,
        batch: &[OwnerVectors],
    ) -> Result<(), StorageError> {
        let mut tx = self.begin_locked().await?;
        embeddings::put(&mut tx, index_version, batch).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn prune_embeddings(&self) -> Result<u64, StorageError> {
        let mut tx = self.begin_locked().await?;
        let pruned = embeddings::prune(&mut tx).await?;
        tx.commit().await?;
        Ok(pruned)
    }

    async fn brief_rows(&self) -> Result<BriefRows, StorageError> {
        persona::brief(&self.pool).await
    }

    async fn persona_section(&self, s: PersonaSection) -> Result<Option<PersonaRow>, StorageError> {
        persona::get(&self.pool, s).await
    }

    async fn changes_after(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<LoggedChange>, StorageError> {
        apply::changes_after(&self.pool, after_seq, limit).await
    }

    async fn pending_changes(&self, limit: u32) -> Result<Vec<LoggedChange>, StorageError> {
        apply::pending_changes(&self.pool, limit).await
    }

    async fn pending_count(&self) -> Result<u64, StorageError> {
        apply::pending_count(&self.pool).await
    }

    async fn mark_pushed(&self, up_to_seq: i64) -> Result<u64, StorageError> {
        let mut tx = self.begin_locked().await?;
        let marked = apply::mark_pushed(&mut *tx, up_to_seq).await?;
        tx.commit().await?;
        Ok(marked)
    }

    async fn pull_cursor(&self) -> Result<i64, StorageError> {
        apply::pull_cursor(&self.pool).await
    }

    async fn changes_head(&self) -> Result<i64, StorageError> {
        apply::changes_head(&self.pool).await
    }

    async fn activity(
        &self,
        f: &ActivityFilter,
        limit: u32,
    ) -> Result<Vec<LoggedChange>, StorageError> {
        activity::activity(&self.pool, f, limit).await
    }

    async fn activity_facets(&self) -> Result<ActivityFacetRows, StorageError> {
        activity::activity_facets(&self.pool).await
    }

    async fn has_change(&self, entity_id: Uuid) -> Result<bool, StorageError> {
        apply::has_change(&self.pool, entity_id).await
    }

    async fn blob_hashes(&self) -> Result<Vec<(String, i64)>, StorageError> {
        apply::blob_hashes(&self.pool).await
    }

    async fn blob_size(&self, sha256: &str) -> Result<Option<i64>, StorageError> {
        apply::blob_size(&self.pool, sha256).await
    }

    async fn dismissed_losers(
        &self,
        s: PersonaSection,
    ) -> Result<Vec<(Hlc, String)>, StorageError> {
        persona::dismissed(&self.pool, s).await
    }

    async fn dismiss_loser(
        &self,
        s: PersonaSection,
        rev: Hlc,
        device: &str,
    ) -> Result<(), StorageError> {
        persona::dismiss(&self.pool, s, rev, device).await
    }

    async fn persona_versions(
        &self,
        s: PersonaSection,
    ) -> Result<Vec<PersonaVersion>, StorageError> {
        apply::persona_versions(&self.pool, s).await
    }

    async fn conversations_by_external_prefix(
        &self,
        prefix: &str,
    ) -> Result<Vec<ConversationRef>, StorageError> {
        apply::conversations_by_external_prefix(&self.pool, prefix).await
    }

    async fn list_nodes(
        &self,
        f: &NodeListFilter,
        sort: NodeSort,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<NodeListRow>, StorageError> {
        library::nodes(&self.pool, f, sort, at, limit).await
    }

    async fn suggest_nodes(
        &self,
        folded: &str,
        limit: u32,
    ) -> Result<Vec<SuggestRow>, StorageError> {
        library::suggest(&self.pool, folded, limit).await
    }

    async fn list_dictionary(
        &self,
        folded: Option<&str>,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<DictionaryRow>, StorageError> {
        dictionary::list(&self.pool, folded, at, limit).await
    }

    async fn list_documents(
        &self,
        f: &DocListFilter,
        sort: DateSort,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<DocListRow>, StorageError> {
        library::documents(&self.pool, f, sort, at, limit).await
    }

    async fn timeline_periods(
        &self,
        year: Option<&str>,
        nodes: &[Uuid],
    ) -> Result<Vec<PeriodRow>, StorageError> {
        timeline::periods(&self.pool, year, nodes).await
    }

    async fn timeline_memories(
        &self,
        period: &str,
        nodes: &[Uuid],
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<TimelineRow>, StorageError> {
        timeline::memories(&self.pool, period, nodes, at, limit).await
    }

    async fn timeline_choices(&self, node: Option<Uuid>) -> Result<Vec<NodeRef>, StorageError> {
        timeline::choices(&self.pool, node).await
    }

    async fn thread_statements(&self, node: Uuid) -> Result<Vec<LoggedChange>, StorageError> {
        detail::thread_statements(&self.pool, node).await
    }

    async fn node_history(
        &self,
        node: Uuid,
        before: Option<&HistoryKey>,
        limit: u32,
    ) -> Result<NodeHistoryRows, StorageError> {
        detail::node_history(&self.pool, node, before, limit).await
    }

    async fn document_original(&self, id: Uuid) -> Result<Option<OriginalText>, StorageError> {
        detail::document_original(&self.pool, id).await
    }

    async fn relation(&self, edge: Uuid) -> Result<Option<RelationRow>, StorageError> {
        detail::relation(&self.pool, edge).await
    }

    async fn list_conversations(
        &self,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<ConversationRow>, StorageError> {
        library::conversations(&self.pool, at, limit).await
    }

    async fn conversation(
        &self,
        id: Uuid,
    ) -> Result<Option<(ConversationRow, String)>, StorageError> {
        library::conversation(&self.pool, id).await
    }

    async fn redacted_ids(&self, target: RedactTarget) -> Result<Vec<Uuid>, StorageError> {
        apply::redacted_ids(&self.pool, target).await
    }

    async fn tombstoned(&self, ids: &[Uuid]) -> Result<Vec<Uuid>, StorageError> {
        apply::tombstoned(&self.pool, ids).await
    }

    async fn purge_pending(&self) -> Result<bool, StorageError> {
        apply::purge_pending(&self.pool).await
    }

    async fn purge_disk(&self) -> Result<Purge, StorageError> {
        if !apply::purge_pending(&self.pool).await? {
            return Ok(Purge::Clean);
        }
        sqlx::query(PURGE_VACUUM).execute(&self.pool).await?;
        sqlx::query("DELETE FROM local_meta WHERE key = 'purge_pending'")
            .execute(&self.pool)
            .await?;
        Ok(Purge::Done)
    }

    async fn close(&self) {
        let _ = PgStorage::close(self).await;
    }
}
