use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePool, SqlitePoolOptions, SqliteRow,
    SqliteSynchronous,
};
use sqlx::{ConnectOptions, Connection, Row};
use uuid::Uuid;

use super::{
    ActivityFacetRows, ActivityFilter, BriefRows, ConversationRef, ConversationRow, DateSort,
    DictionaryRow, DocLine, DocListFilter, DocListRow, DocRef, DocumentRow, EdgeDir, EdgeRow,
    EmbedSources, GraphRows, HistoryKey, ListRows, LoggedChange, NodeCardRows, NodeHistoryRows,
    NodeListFilter, NodeListRow, NodeRef, NodeSort, OriginalText, OwnerVectors, PageAt, PeriodRow,
    PersonaRow, PersonaVersion, Purge, RelationRow, SnapshotRows, Storage, StorageError,
    SuggestRow, TimelineRow, WriteTx,
};
use crate::domain::handle::{render, shortest_unique_len};
use crate::domain::{
    Author, DocKind, HandleKind, Hlc, LangTag, NodeType, PersonaSection, RedactTarget,
    ThreadStatement,
};

const PREFIX_LIMIT: i64 = 6;

pub(super) const NODES_BY_PREFIX: &str = "SELECT DISTINCT s.id, s.handle, s.type, s.name FROM nodes n \
     LEFT JOIN node_redirects r ON r.loser_id = n.id \
     JOIN nodes s ON s.id = coalesce(r.survivor_id, n.id) \
     WHERE n.handle >= ?1 AND n.handle < ?2 AND s.deleted_at IS NULL ORDER BY s.handle LIMIT ?3";

macro_rules! doc_ref_select {
    ($tail:literal) => {
        concat!(
            "SELECT id, handle, kind, COALESCE(occurred_at, \
             strftime('%Y-%m-%d', created_at / 1000, 'unixepoch')) AS date_label \
             FROM documents ",
            $tail
        )
    };
}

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

pub use auth::changes_is_empty;
pub use write::SqliteWriteTx;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Device,
    Cloud,
}

pub const CLOUD_DEVICE_ID: &str = "cloud";

pub struct SqliteStorage {
    writer: SqlitePool,
    reader: SqlitePool,
    device_id: String,
    generation: Arc<AtomicU64>,
    _lock: File,
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> StorageError + '_ {
    move |source| StorageError::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn lock_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".lock");
    PathBuf::from(s)
}

pub(crate) fn create_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    fs::create_dir_all(dir)
}

pub(crate) fn private_open(opts: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts
}

fn acquire_lock(path: &Path) -> Result<File, StorageError> {
    let lock_file = lock_path(path);
    let file = private_open(OpenOptions::new().create(true).write(true))
        .open(&lock_file)
        .map_err(io_err(&lock_file))?;
    file.try_lock().map_err(|_| StorageError::Locked {
        path: path.to_path_buf(),
    })?;
    Ok(file)
}

fn prepare_db_file(path: &Path) -> Result<(), StorageError> {
    if !path.exists() {
        private_open(OpenOptions::new().write(true).create_new(true))
            .open(path)
            .map_err(io_err(path))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(io_err(path))?;
    }
    Ok(())
}

fn connect_options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Full)
        .busy_timeout(Duration::from_secs(5))
        .foreign_keys(true)
        .pragma("secure_delete", "ON")
        .disable_statement_logging()
}

pub(super) fn uuid_col(row: &SqliteRow, col: &str) -> Result<Uuid, StorageError> {
    Ok(row.try_get::<Uuid, _>(col)?)
}

fn parse_col<T: FromStr>(
    row: &SqliteRow,
    col: &str,
    what: &'static str,
) -> Result<T, StorageError> {
    row.try_get::<String, _>(col)?
        .parse()
        .map_err(|_| StorageError::Corrupt(what))
}

pub(super) fn thread_statement(row: &SqliteRow) -> Result<Option<ThreadStatement>, StorageError> {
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

pub(super) fn node_ref(row: &SqliteRow) -> Result<NodeRef, StorageError> {
    Ok(NodeRef {
        id: uuid_col(row, "id")?,
        handle_key: row.try_get("handle")?,
        node_type: parse_col::<NodeType>(row, "type", "unknown node type")?,
        name: row.try_get("name")?,
    })
}

fn doc_ref(row: &SqliteRow) -> Result<DocRef, StorageError> {
    Ok(DocRef {
        id: uuid_col(row, "id")?,
        handle_key: row.try_get("handle")?,
        kind: parse_col::<DocKind>(row, "kind", "unknown document kind")?,
        date_label: row.try_get("date_label")?,
    })
}

pub(super) fn document_row(r: &SqliteRow) -> Result<DocumentRow, StorageError> {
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

impl SqliteStorage {
    pub async fn vacuum_into(src: &Path, dst: &Path) -> Result<(), StorageError> {
        let target = dst.to_str().ok_or_else(|| StorageError::Io {
            path: dst.to_path_buf(),
            source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "path is not UTF-8"),
        })?;
        private_open(OpenOptions::new().write(true).create_new(true))
            .open(dst)
            .map_err(|source| match source.kind() {
                std::io::ErrorKind::AlreadyExists => StorageError::Io {
                    path: dst.to_path_buf(),
                    source: std::io::Error::new(
                        source.kind(),
                        format!("backup {} exists; choose another path", dst.display()),
                    ),
                },
                _ => StorageError::Io {
                    path: dst.to_path_buf(),
                    source,
                },
            })?;
        let copied = async {
            let mut conn = SqliteConnectOptions::new()
                .filename(src)
                .read_only(true)
                .busy_timeout(Duration::from_secs(5))
                .disable_statement_logging()
                .connect()
                .await?;
            sqlx::query("VACUUM INTO ?1")
                .bind(target)
                .execute(&mut conn)
                .await?;
            conn.close().await
        }
        .await;
        if let Err(e) = copied {
            let _ = fs::remove_file(dst);
            return Err(e.into());
        }
        Ok(())
    }

    pub async fn snapshot(src: &Path, dst: &Path) -> Result<Self, StorageError> {
        fs::metadata(src).map_err(io_err(src))?;
        if let Some(dir) = dst.parent().filter(|d| !d.as_os_str().is_empty()) {
            create_dir(dir).map_err(io_err(dir))?;
        }
        Self::vacuum_into(src, dst).await?;
        Self::open(dst).await
    }

    pub async fn backup_to(&self, dst: &Path) -> Result<(), StorageError> {
        let target = dst.to_str().ok_or_else(|| StorageError::Io {
            path: dst.to_path_buf(),
            source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "path is not UTF-8"),
        })?;
        sqlx::query("VACUUM INTO ?1")
            .bind(target)
            .execute(&self.writer)
            .await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dst, fs::Permissions::from_mode(0o600)).map_err(io_err(dst))?;
        }
        Ok(())
    }

    pub async fn open(path: &Path) -> Result<Self, StorageError> {
        Self::open_with(path, Role::Device).await
    }

    pub async fn open_with(path: &Path, role: Role) -> Result<Self, StorageError> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            create_dir(dir).map_err(io_err(dir))?;
        }
        let lock = acquire_lock(path)?;
        prepare_db_file(path)?;

        let options = connect_options(path);
        let writer = SqlitePoolOptions::new()
            .max_connections(1)
            .min_connections(1)
            .connect_with(options.clone())
            .await?;
        sqlx::migrate!("./src/storage/sqlite/migrations")
            .run(&writer)
            .await?;

        sqlx::query("INSERT OR IGNORE INTO local_meta (key, value) VALUES ('device_id', ?1)")
            .bind(match role {
                Role::Device => Uuid::now_v7().hyphenated().to_string(),
                Role::Cloud => CLOUD_DEVICE_ID.to_owned(),
            })
            .execute(&writer)
            .await?;
        let device_id: String =
            sqlx::query_scalar("SELECT value FROM local_meta WHERE key = 'device_id'")
                .fetch_one(&writer)
                .await?;
        if (device_id == CLOUD_DEVICE_ID) != (role == Role::Cloud) {
            return Err(StorageError::RoleMismatch {
                path: path.to_path_buf(),
                found: if role == Role::Cloud {
                    "device"
                } else {
                    "cloud"
                },
            });
        }

        let reader = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(options.read_only(true))
            .await?;
        Ok(Self {
            writer,
            reader,
            device_id,
            generation: Arc::new(AtomicU64::new(0)),
            _lock: lock,
        })
    }

    async fn edges_of(&self, id: Uuid, dir: EdgeDir) -> Result<Vec<EdgeRow>, StorageError> {
        let sql = match dir {
            EdgeDir::Out => {
                "SELECT e.type AS edge_type, e.note, n.id, n.handle, n.type, n.name FROM edges e \
                 JOIN nodes n ON n.id = e.dst_id \
                 WHERE e.src_id = ?1 AND e.deleted_at IS NULL AND n.deleted_at IS NULL \
                 ORDER BY e.created_at, e.id"
            }
            EdgeDir::In => {
                "SELECT e.type AS edge_type, e.note, n.id, n.handle, n.type, n.name FROM edges e \
                 JOIN nodes n ON n.id = e.src_id \
                 WHERE e.dst_id = ?1 AND e.deleted_at IS NULL AND n.deleted_at IS NULL \
                 ORDER BY e.created_at, e.id"
            }
        };
        let rows = sqlx::query(sql).bind(id).fetch_all(&self.reader).await?;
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
impl Storage for SqliteStorage {
    fn device_id(&self) -> &str {
        &self.device_id
    }

    async fn last_hlc(&self) -> Result<Option<Hlc>, StorageError> {
        let max: Option<String> = sqlx::query_scalar("SELECT max(hlc) FROM changes")
            .fetch_one(&self.reader)
            .await?;
        max.map(|s| Hlc::parse(&s).map_err(|_| StorageError::Corrupt("bad hlc in changes")))
            .transpose()
    }

    async fn begin_write(&self) -> Result<Box<dyn WriteTx>, StorageError> {
        let tx = self.writer.begin_with("BEGIN IMMEDIATE").await?;
        Ok(Box::new(SqliteWriteTx::new(tx, self.generation.clone())))
    }

    async fn nodes_by_prefix(&self, prefix: &str) -> Result<Vec<NodeRef>, StorageError> {
        let (lo, hi) = prefix_range(prefix);
        let rows = sqlx::query(NODES_BY_PREFIX)
            .bind(lo)
            .bind(hi)
            .bind(PREFIX_LIMIT)
            .fetch_all(&self.reader)
            .await?;
        rows.iter().map(node_ref).collect()
    }

    async fn documents_by_prefix(&self, prefix: &str) -> Result<Vec<DocRef>, StorageError> {
        let (lo, hi) = prefix_range(prefix);
        let rows = sqlx::query(doc_ref_select!(
            "WHERE handle >= ?1 AND handle < ?2 AND deleted_at IS NULL ORDER BY handle LIMIT ?3"
        ))
        .bind(lo)
        .bind(hi)
        .bind(PREFIX_LIMIT)
        .fetch_all(&self.reader)
        .await?;
        rows.iter().map(doc_ref).collect()
    }

    async fn node_card(&self, id: Uuid) -> Result<Option<NodeCardRows>, StorageError> {
        let Some(row) = sqlx::query(
            "SELECT id, handle, type, name, summary, thread_status, thread_stated_at \
             FROM nodes WHERE id = ?1 AND deleted_at IS NULL",
        )
        .bind(id)
        .fetch_optional(&self.reader)
        .await?
        else {
            return Ok(None);
        };
        let aliases = sqlx::query_scalar(
            "SELECT alias FROM node_aliases WHERE node_id = ?1 ORDER BY alias_norm",
        )
        .bind(id)
        .fetch_all(&self.reader)
        .await?;
        let mut edges = self.edges_of(id, EdgeDir::Out).await?;
        edges.extend(self.edges_of(id, EdgeDir::In).await?);
        let doc_rows = sqlx::query(
            "SELECT d.id, d.handle, d.kind, \
             COALESCE(d.occurred_at, strftime('%Y-%m-%d', d.created_at / 1000, 'unixepoch')) AS date_label, \
             substr(d.text, 1, instr(d.text || char(10), char(10)) - 1) AS first_line \
             FROM node_documents nd JOIN documents d ON d.id = nd.document_id \
             WHERE nd.node_id = ?1 AND nd.deleted_at IS NULL AND d.deleted_at IS NULL \
             ORDER BY d.created_at DESC, d.id",
        )
        .bind(id)
        .fetch_all(&self.reader)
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
             COALESCE(occurred_at, strftime('%Y-%m-%d', created_at / 1000, 'unixepoch')) AS date_label \
             FROM documents WHERE id = ?1 AND deleted_at IS NULL"
        )
        .bind(id)
        .fetch_optional(&self.reader)
        .await?;
        row.as_ref().map(document_row).transpose()
    }

    async fn document_nodes(&self, id: Uuid) -> Result<Vec<NodeRef>, StorageError> {
        let rows = sqlx::query(
            "SELECT n.id, n.handle, n.type, n.name FROM node_documents nd \
             JOIN nodes n ON n.id = nd.node_id \
             WHERE nd.document_id = ?1 AND nd.deleted_at IS NULL AND n.deleted_at IS NULL \
             ORDER BY n.name_norm, n.id",
        )
        .bind(id)
        .fetch_all(&self.reader)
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
                "SELECT max(handle) FROM nodes WHERE handle < ?1",
                "SELECT min(handle) FROM nodes WHERE handle > ?1",
            ),
            HandleKind::Document => (
                "SELECT max(handle) FROM documents WHERE handle < ?1",
                "SELECT min(handle) FROM documents WHERE handle > ?1",
            ),
        };
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            let prev: Option<String> = sqlx::query_scalar(prev_sql)
                .bind(key)
                .fetch_one(&self.reader)
                .await?;
            let next: Option<String> = sqlx::query_scalar(next_sql)
                .bind(key)
                .fetch_one(&self.reader)
                .await?;
            let len = shortest_unique_len(key, prev.as_deref(), next.as_deref());
            out.push(render(kind, key, len));
        }
        Ok(out)
    }

    async fn quick_check(&self) -> Result<bool, StorageError> {
        let rows: Vec<String> = sqlx::query_scalar("PRAGMA quick_check")
            .fetch_all(&self.reader)
            .await?;
        Ok(rows == ["ok"])
    }

    fn commit_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    async fn recall_snapshot(&self) -> Result<SnapshotRows, StorageError> {
        recall::snapshot(&self.reader).await
    }

    async fn graph_rows(&self) -> Result<GraphRows, StorageError> {
        graph::graph_rows(&self.reader).await
    }

    async fn fts_nodes(&self, terms: &[String], limit: u32) -> Result<Vec<Uuid>, StorageError> {
        recall::fts_nodes(&self.reader, terms, limit).await
    }

    async fn fts_documents(&self, terms: &[String], limit: u32) -> Result<Vec<Uuid>, StorageError> {
        recall::fts_documents(&self.reader, terms, limit).await
    }

    async fn embed_sources(&self) -> Result<EmbedSources, StorageError> {
        embeddings::sources(&self.reader).await
    }

    async fn load_embeddings(
        &self,
        index_version: &str,
    ) -> Result<Vec<OwnerVectors>, StorageError> {
        embeddings::load(&self.reader, index_version).await
    }

    async fn put_embeddings(
        &self,
        index_version: &str,
        batch: &[OwnerVectors],
    ) -> Result<(), StorageError> {
        embeddings::put(&self.writer, index_version, batch).await
    }

    async fn prune_embeddings(&self) -> Result<u64, StorageError> {
        embeddings::prune(&self.writer).await
    }

    async fn brief_rows(&self) -> Result<BriefRows, StorageError> {
        persona::brief(&self.reader).await
    }

    async fn persona_section(&self, s: PersonaSection) -> Result<Option<PersonaRow>, StorageError> {
        persona::get(&self.reader, s).await
    }

    async fn changes_after(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<LoggedChange>, StorageError> {
        apply::changes_after(&self.reader, after_seq, limit).await
    }

    async fn pending_changes(&self, limit: u32) -> Result<Vec<LoggedChange>, StorageError> {
        apply::pending_changes(&self.reader, limit).await
    }

    async fn pending_count(&self) -> Result<u64, StorageError> {
        apply::pending_count(&self.reader).await
    }

    async fn mark_pushed(&self, up_to_seq: i64) -> Result<u64, StorageError> {
        apply::mark_pushed(&self.writer, up_to_seq).await
    }

    async fn pull_cursor(&self) -> Result<i64, StorageError> {
        apply::pull_cursor(&self.reader).await
    }

    async fn changes_head(&self) -> Result<i64, StorageError> {
        apply::changes_head(&self.reader).await
    }

    async fn activity(
        &self,
        f: &ActivityFilter,
        limit: u32,
    ) -> Result<Vec<LoggedChange>, StorageError> {
        activity::activity(&self.reader, f, limit).await
    }

    async fn activity_facets(&self) -> Result<ActivityFacetRows, StorageError> {
        activity::activity_facets(&self.reader).await
    }

    async fn has_change(&self, entity_id: Uuid) -> Result<bool, StorageError> {
        apply::has_change(&self.reader, entity_id).await
    }

    async fn blob_hashes(&self) -> Result<Vec<(String, i64)>, StorageError> {
        apply::blob_hashes(&self.reader).await
    }

    async fn blob_size(&self, sha256: &str) -> Result<Option<i64>, StorageError> {
        apply::blob_size(&self.reader, sha256).await
    }

    async fn dismissed_losers(
        &self,
        s: PersonaSection,
    ) -> Result<Vec<(Hlc, String)>, StorageError> {
        persona::dismissed(&self.reader, s).await
    }

    async fn dismiss_loser(
        &self,
        s: PersonaSection,
        rev: Hlc,
        device: &str,
    ) -> Result<(), StorageError> {
        persona::dismiss(&self.writer, s, rev, device).await
    }

    async fn persona_versions(
        &self,
        s: PersonaSection,
    ) -> Result<Vec<PersonaVersion>, StorageError> {
        apply::persona_versions(&self.reader, s).await
    }

    async fn conversations_by_external_prefix(
        &self,
        prefix: &str,
    ) -> Result<Vec<ConversationRef>, StorageError> {
        apply::conversations_by_external_prefix(&self.reader, prefix).await
    }

    async fn list_nodes(
        &self,
        f: &NodeListFilter,
        sort: NodeSort,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<NodeListRow>, StorageError> {
        library::nodes(&self.reader, f, sort, at, limit).await
    }

    async fn suggest_nodes(
        &self,
        folded: &str,
        limit: u32,
    ) -> Result<Vec<SuggestRow>, StorageError> {
        library::suggest(&self.reader, folded, limit).await
    }

    async fn list_dictionary(
        &self,
        folded: Option<&str>,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<DictionaryRow>, StorageError> {
        dictionary::list(&self.reader, folded, at, limit).await
    }

    async fn list_documents(
        &self,
        f: &DocListFilter,
        sort: DateSort,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<DocListRow>, StorageError> {
        library::documents(&self.reader, f, sort, at, limit).await
    }

    async fn timeline_periods(
        &self,
        year: Option<&str>,
        nodes: &[Uuid],
    ) -> Result<Vec<PeriodRow>, StorageError> {
        timeline::periods(&self.reader, year, nodes).await
    }

    async fn timeline_memories(
        &self,
        period: &str,
        nodes: &[Uuid],
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<TimelineRow>, StorageError> {
        timeline::memories(&self.reader, period, nodes, at, limit).await
    }

    async fn timeline_choices(&self, node: Option<Uuid>) -> Result<Vec<NodeRef>, StorageError> {
        timeline::choices(&self.reader, node).await
    }

    async fn thread_statements(&self, node: Uuid) -> Result<Vec<LoggedChange>, StorageError> {
        detail::thread_statements(&self.reader, node).await
    }

    async fn node_history(
        &self,
        node: Uuid,
        before: Option<&HistoryKey>,
        limit: u32,
    ) -> Result<NodeHistoryRows, StorageError> {
        detail::node_history(&self.reader, node, before, limit).await
    }

    async fn document_original(&self, id: Uuid) -> Result<Option<OriginalText>, StorageError> {
        detail::document_original(&self.reader, id).await
    }

    async fn relation(&self, edge: Uuid) -> Result<Option<RelationRow>, StorageError> {
        detail::relation(&self.reader, edge).await
    }

    async fn list_conversations(
        &self,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<ConversationRow>, StorageError> {
        library::conversations(&self.reader, at, limit).await
    }

    async fn conversation(
        &self,
        id: Uuid,
    ) -> Result<Option<(ConversationRow, String)>, StorageError> {
        library::conversation(&self.reader, id).await
    }

    async fn redacted_ids(&self, target: RedactTarget) -> Result<Vec<Uuid>, StorageError> {
        apply::redacted_ids(&self.reader, target).await
    }

    async fn tombstoned(&self, ids: &[Uuid]) -> Result<Vec<Uuid>, StorageError> {
        apply::tombstoned(&self.reader, ids).await
    }

    async fn purge_pending(&self) -> Result<bool, StorageError> {
        apply::purge_pending(&self.reader).await
    }

    async fn purge_disk(&self) -> Result<Purge, StorageError> {
        if !apply::purge_pending(&self.writer).await? {
            return Ok(Purge::Clean);
        }
        for optimize in [
            "INSERT INTO node_fts(node_fts) VALUES('optimize')",
            "INSERT INTO doc_fts(doc_fts) VALUES('optimize')",
        ] {
            sqlx::query(optimize).execute(&self.writer).await?;
        }
        sqlx::query("VACUUM").execute(&self.writer).await?;
        let (busy, _, _): (i64, i64, i64) = sqlx::query_as("PRAGMA wal_checkpoint(TRUNCATE)")
            .fetch_one(&self.writer)
            .await?;
        if busy != 0 {
            return Ok(Purge::Busy);
        }
        sqlx::query("DELETE FROM local_meta WHERE key = 'purge_pending'")
            .execute(&self.writer)
            .await?;
        Ok(Purge::Done)
    }

    async fn close(&self) {
        self.reader.close().await;
        self.writer.close().await;
    }
}
