use std::path::PathBuf;

use async_trait::async_trait;
use uuid::Uuid;

use crate::domain::{
    AttachmentOwner, Author, ChangeRecord, DocKind, EdgeType, HandleKind, Hlc, LangTag, NodeType,
    OriginalEntity, OriginalField, PersonaSection, RedactTarget, Stamp, StampField, StampRule,
    ThreadStatement,
};

pub mod blob;
pub mod postgres;
pub mod sqlite;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("database {path} is in use by another process")]
    Locked { path: PathBuf },
    #[error("database {label} is in use by another process")]
    PostgresLocked { label: String },
    #[error("database {path} belongs to a {found}, not the role it was opened for")]
    RoleMismatch { path: PathBuf, found: &'static str },
    #[error("database {label} belongs to a device; PostgreSQL requires a cloud database")]
    PostgresRoleMismatch { label: String },
    #[error("corrupt row: {0}")]
    Corrupt(&'static str),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

impl StorageError {
    pub fn kind(&self) -> &'static str {
        match self {
            StorageError::Sqlx(_) => "sqlx",
            StorageError::Migrate(_) => "migrate",
            StorageError::Io { .. } => "io",
            StorageError::Locked { .. } | StorageError::PostgresLocked { .. } => "locked",
            StorageError::RoleMismatch { .. } | StorageError::PostgresRoleMismatch { .. } => {
                "role_mismatch"
            }
            StorageError::Corrupt(_) => "corrupt",
            StorageError::Json(_) => "json",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeRef {
    pub id: Uuid,
    pub handle_key: String,
    pub node_type: NodeType,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocRef {
    pub id: Uuid,
    pub handle_key: String,
    pub kind: DocKind,
    pub date_label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationRef {
    pub id: Uuid,
    pub client: String,
    pub external_id: String,
    pub title: String,
    pub started_at: Option<i64>,
    pub msg_count: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct NewNode {
    pub id: Uuid,
    pub handle_key: String,
    pub node_type: NodeType,
    pub name: String,
    pub name_norm: String,
    pub summary: Option<String>,
    pub at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct NewDocument {
    pub id: Uuid,
    pub handle_key: String,
    pub kind: DocKind,
    pub author: Author,
    pub client: String,
    pub lang: LangTag,
    pub text: String,
    pub text_hash: String,
    pub occurred_at: Option<String>,
    pub at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct NewEdge {
    pub id: Uuid,
    pub src: Uuid,
    pub dst: Uuid,
    pub edge_type: String,
    pub note: Option<String>,
    pub source_doc_id: Option<Uuid>,
    pub at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct NewOriginal {
    pub entity_id: Uuid,
    pub entity: OriginalEntity,
    pub field: OriginalField,
    pub lang: LangTag,
    pub text: String,
    pub at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct NewBlob {
    pub sha256: String,
    pub mime: String,
    pub size: i64,
    pub at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct NewAttachment {
    pub owner_id: Uuid,
    pub owner: AttachmentOwner,
    pub blob_sha256: String,
    pub caption: Option<String>,
    pub at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct NewConversation {
    pub id: Uuid,
    pub client: String,
    pub external_id: String,
    pub title: String,
    pub text: String,
    pub project: Option<String>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub msg_count: Option<i64>,
    pub raw_sha256: Option<String>,
    pub at_ms: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableCounts {
    pub nodes: u64,
    pub node_aliases: u64,
    pub edges: u64,
    pub documents: u64,
    pub node_documents: u64,
    pub originals: u64,
    pub persona: u64,
    pub conversations: u64,
    pub blobs: u64,
    pub attachments: u64,
    pub changes: u64,
}

#[derive(Clone, Debug)]
pub struct DocumentRow {
    pub doc: DocRef,
    pub author: Author,
    pub client: String,
    pub lang: LangTag,
    pub text: String,
    pub text_hash: String,
    pub occurred_at: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub struct RelationRow {
    pub note: Option<String>,
    pub recorded_at: i64,
    pub source: Option<DocumentRow>,
    /// The edge was saved with a document that has since been forgotten.
    pub had_source: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeDir {
    Out,
    In,
}

#[derive(Clone, Debug)]
pub struct EdgeRow {
    pub dir: EdgeDir,
    pub edge_type: String,
    pub note: Option<String>,
    pub other: NodeRef,
}

#[derive(Clone, Debug)]
pub struct DocLine {
    pub doc: DocRef,
    pub first_line: String,
}

#[derive(Clone, Debug)]
pub struct NodeCardRows {
    pub node: NodeRef,
    pub summary: Option<String>,
    pub statement: Option<ThreadStatement>,
    pub aliases: Vec<String>,
    pub edges: Vec<EdgeRow>,
    pub docs: Vec<DocLine>,
}

#[derive(Clone, Debug)]
pub struct NormRow {
    pub node_id: Uuid,
    pub norm: String,
}

#[derive(Clone, Copy, Debug)]
pub struct EdgePair {
    pub src: Uuid,
    pub dst: Uuid,
}

#[derive(Clone, Debug)]
pub struct GraphEdgeRow {
    pub src: Uuid,
    pub dst: Uuid,
    pub edge_type: String,
}

#[derive(Clone, Debug)]
pub struct GraphNodeRow {
    pub node: NodeRef,
    pub prev_handle: Option<String>,
    pub next_handle: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct GraphRows {
    pub nodes: Vec<GraphNodeRow>,
    pub edges: Vec<GraphEdgeRow>,
}

#[derive(Clone, Copy, Debug)]
pub struct DocLink {
    pub node_id: Uuid,
    pub doc_id: Uuid,
}

#[derive(Clone, Debug)]
pub struct SnapshotDoc {
    pub doc: DocRef,
    pub author: Author,
    pub client: String,
    pub lang: LangTag,
    pub occurred_at: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct SnapshotRows {
    pub nodes: Vec<NodeRef>,
    pub norms: Vec<NormRow>,
    pub edges: Vec<EdgePair>,
    pub links: Vec<DocLink>,
    pub docs: Vec<SnapshotDoc>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EmbedOwner {
    Node,
    Document,
}

#[derive(Clone, Debug)]
pub struct NodeSource {
    pub id: Uuid,
    pub node_type: NodeType,
    pub name: String,
    pub aliases: Vec<String>,
    pub summary: Option<String>,
}

#[derive(Clone, Debug)]
pub struct DocSource {
    pub id: Uuid,
    pub text_hash: String,
}

#[derive(Clone, Debug, Default)]
pub struct EmbedSources {
    pub nodes: Vec<NodeSource>,
    pub docs: Vec<DocSource>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChunkVector {
    pub start: u32,
    pub end: u32,
    pub vector: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OwnerVectors {
    pub owner: EmbedOwner,
    pub id: Uuid,
    pub content_hash: String,
    pub chunks: Vec<ChunkVector>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonaRow {
    pub section: PersonaSection,
    pub content: String,
    pub updated_by: String,
    pub rev: Hlc,
}

#[derive(Clone, Debug)]
pub struct TermRow {
    pub name: String,
    pub aliases: Vec<String>,
    pub summary: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SelfRow {
    pub node: NodeRef,
    pub summary: Option<String>,
}

#[derive(Clone, Debug)]
pub struct DocDate {
    pub occurred_at: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub struct ThreadRow {
    pub node: NodeRef,
    pub summary: Option<String>,
    pub created_at: i64,
    pub statement: Option<ThreadStatement>,
    pub docs: Vec<DocDate>,
}

#[derive(Clone, Debug, Default)]
pub struct BriefRows {
    pub persona: Vec<PersonaRow>,
    pub self_node: Option<SelfRow>,
    pub terms: Vec<TermRow>,
    /// Open threads only, unsorted.
    pub threads: Vec<ThreadRow>,
    pub nodes: u64,
    pub docs: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoggedChange {
    pub seq: i64,
    pub record: ChangeRecord,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryKey {
    pub hlc: Hlc,
    pub seq: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivityFilter {
    pub from: Hlc,
    pub below: HistoryKey,
    pub entity: Option<String>,
    pub op: Option<String>,
    pub device: Option<String>,
    pub client: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivityFacetRows {
    pub devices: Vec<(String, Option<String>)>,
    pub clients: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct NodeHistoryRows {
    pub group: Vec<Uuid>,
    pub changes: Vec<LoggedChange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OriginalText {
    pub lang: LangTag,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgeOrigin {
    pub src: Uuid,
    pub dst: Uuid,
    pub edge_type: EdgeType,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeKey {
    pub node_type: NodeType,
    pub norm: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonaVersion {
    pub rev: Hlc,
    pub device_id: String,
    pub client: String,
    pub base_rev: Hlc,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewToken {
    pub token_id: Uuid,
    pub digest: [u8; 32],
    pub name: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenRow {
    pub token_id: Uuid,
    pub name: String,
    pub created_at: i64,
    pub revoked_at: Option<i64>,
    pub last_seen_at: Option<i64>,
    pub pull_cursor: Option<i64>,
    pub device_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contact {
    pub at: i64,
    pub pull_cursor: Option<i64>,
    pub device_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevokeOutcome {
    Revoked,
    AlreadyRevoked,
    NotFound,
}

/// No `Debug`: it holds the password hash.
pub struct TokenReplacement {
    pub presented: [u8; 32],
    pub verified_phc: String,
    pub device_id: String,
    pub token_id: Uuid,
    pub digest: [u8; 32],
    pub now: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplaceOutcome {
    Replaced { old: Uuid },
    UnknownToken,
    PasswordChanged,
}

#[async_trait]
pub trait CloudAuthStore: Send + Sync {
    async fn insert_admin_if_absent(&self, phc: &str, now: i64) -> Result<bool, StorageError>;
    async fn set_admin(&self, phc: &str, now: i64) -> Result<(), StorageError>;
    async fn admin_phc(&self) -> Result<Option<String>, StorageError>;
    async fn insert_token(&self, token: &NewToken) -> Result<(), StorageError>;
    async fn active_token(&self, digest: &[u8; 32]) -> Result<Option<Uuid>, StorageError>;
    async fn record_contact(&self, token_id: Uuid, contact: &Contact) -> Result<(), StorageError>;
    async fn list_tokens(&self) -> Result<Vec<TokenRow>, StorageError>;
    async fn revoke_token(&self, token_id: Uuid, now: i64) -> Result<RevokeOutcome, StorageError>;
    /// In one transaction: revokes the presented token and every active one of the device,
    /// then issues the new one under the presented token's name.
    async fn replace_token(&self, r: &TokenReplacement) -> Result<ReplaceOutcome, StorageError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purge {
    Clean,
    Done,
    Busy,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    pub id: Uuid,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageKey {
    pub ms: i64,
    pub id: Uuid,
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageAt {
    First,
    After(PageKey),
    Before(PageKey),
}

impl PageAt {
    pub(crate) fn parts(&self) -> (bool, Option<&PageKey>) {
        match self {
            PageAt::First => (false, None),
            PageAt::After(k) => (false, Some(k)),
            PageAt::Before(k) => (true, Some(k)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeSort {
    Name,
    Newest,
    Oldest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateSort {
    Newest,
    Oldest,
}

#[derive(Clone, Debug, Default)]
pub struct NodeListFilter {
    pub node_type: Option<NodeType>,
}

#[derive(Clone, Debug, Default)]
pub struct DocListFilter {
    pub kind: Option<DocKind>,
    pub author: Option<Author>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub node: Option<Uuid>,
}

#[derive(Clone, Debug)]
pub struct ListRows<T> {
    pub rows: Vec<T>,
    pub total: u64,
}

#[derive(Clone, Debug)]
pub struct NodeListRow {
    pub node: NodeRef,
    pub summary: Option<String>,
    pub name_norm: String,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub struct PeriodRow {
    pub period: String,
    pub total: u64,
}

#[derive(Clone, Debug)]
pub struct TimelineRow {
    pub id: Uuid,
    pub handle_key: String,
    pub kind: DocKind,
    pub author: Author,
    pub client: String,
    pub lang: LangTag,
    pub head: String,
    pub occurred_at: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub struct DictionaryRow {
    pub entry: NodeListRow,
    pub aliases: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct SuggestRow {
    pub node: NodeRef,
    pub alias: Option<String>,
}

#[derive(Clone, Debug)]
pub struct DocListRow {
    pub doc: DocRef,
    pub author: Author,
    pub client: String,
    pub lang: LangTag,
    pub head: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationRow {
    pub id: Uuid,
    pub client: String,
    pub external_id: String,
    pub title: String,
    pub project: Option<String>,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    pub msg_count: Option<i64>,
    pub sort_ms: i64,
}

#[async_trait]
pub trait Storage: Send + Sync {
    fn device_id(&self) -> &str;
    async fn last_hlc(&self) -> Result<Option<Hlc>, StorageError>;
    async fn begin_write(&self) -> Result<Box<dyn WriteTx>, StorageError>;
    async fn nodes_by_prefix(&self, prefix: &str) -> Result<Vec<NodeRef>, StorageError>;
    async fn documents_by_prefix(&self, prefix: &str) -> Result<Vec<DocRef>, StorageError>;
    async fn node_card(&self, id: Uuid) -> Result<Option<NodeCardRows>, StorageError>;
    async fn document(&self, id: Uuid) -> Result<Option<DocumentRow>, StorageError>;
    async fn document_nodes(&self, id: Uuid) -> Result<Vec<NodeRef>, StorageError>;
    async fn shortest_handles(
        &self,
        kind: HandleKind,
        keys: &[String],
    ) -> Result<Vec<String>, StorageError>;
    fn commit_generation(&self) -> u64;
    async fn quick_check(&self) -> Result<bool, StorageError>;
    async fn recall_snapshot(&self) -> Result<SnapshotRows, StorageError>;
    async fn graph_rows(&self) -> Result<GraphRows, StorageError>;
    async fn fts_nodes(&self, terms: &[String], limit: u32) -> Result<Vec<Uuid>, StorageError>;
    async fn fts_documents(&self, terms: &[String], limit: u32) -> Result<Vec<Uuid>, StorageError>;
    async fn embed_sources(&self) -> Result<EmbedSources, StorageError>;
    async fn load_embeddings(&self, index_version: &str)
    -> Result<Vec<OwnerVectors>, StorageError>;
    async fn put_embeddings(
        &self,
        index_version: &str,
        batch: &[OwnerVectors],
    ) -> Result<(), StorageError>;
    async fn prune_embeddings(&self) -> Result<u64, StorageError>;
    async fn brief_rows(&self) -> Result<BriefRows, StorageError>;
    async fn persona_section(&self, s: PersonaSection) -> Result<Option<PersonaRow>, StorageError>;
    async fn changes_after(
        &self,
        after_seq: i64,
        limit: u32,
    ) -> Result<Vec<LoggedChange>, StorageError>;
    async fn persona_versions(
        &self,
        s: PersonaSection,
    ) -> Result<Vec<PersonaVersion>, StorageError>;
    async fn dismissed_losers(&self, s: PersonaSection)
    -> Result<Vec<(Hlc, String)>, StorageError>;
    async fn dismiss_loser(
        &self,
        s: PersonaSection,
        rev: Hlc,
        device: &str,
    ) -> Result<(), StorageError>;
    async fn pending_changes(&self, limit: u32) -> Result<Vec<LoggedChange>, StorageError>;
    async fn pending_count(&self) -> Result<u64, StorageError>;
    async fn mark_pushed(&self, up_to_seq: i64) -> Result<u64, StorageError>;
    async fn pull_cursor(&self) -> Result<i64, StorageError>;
    async fn changes_head(&self) -> Result<i64, StorageError>;
    async fn activity(
        &self,
        f: &ActivityFilter,
        limit: u32,
    ) -> Result<Vec<LoggedChange>, StorageError>;
    async fn activity_facets(&self) -> Result<ActivityFacetRows, StorageError>;
    async fn has_change(&self, entity_id: Uuid) -> Result<bool, StorageError>;
    async fn blob_hashes(&self) -> Result<Vec<(String, i64)>, StorageError>;
    async fn blob_size(&self, sha256: &str) -> Result<Option<i64>, StorageError>;
    async fn redacted_ids(&self, target: RedactTarget) -> Result<Vec<Uuid>, StorageError>;
    async fn conversations_by_external_prefix(
        &self,
        prefix: &str,
    ) -> Result<Vec<ConversationRef>, StorageError>;
    async fn list_nodes(
        &self,
        f: &NodeListFilter,
        sort: NodeSort,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<NodeListRow>, StorageError>;
    /// Live pages whose folded name or alias contains `folded`, best match first.
    async fn suggest_nodes(
        &self,
        folded: &str,
        limit: u32,
    ) -> Result<Vec<SuggestRow>, StorageError>;
    /// Live `Term` pages and pages with an alias, A to Z; `folded` filters by name or alias.
    async fn list_dictionary(
        &self,
        folded: Option<&str>,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<DictionaryRow>, StorageError>;
    async fn list_documents(
        &self,
        f: &DocListFilter,
        sort: DateSort,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<DocListRow>, StorageError>;
    /// Live documents linked to all of `nodes`, counted by year, or by month inside `year`.
    async fn timeline_periods(
        &self,
        year: Option<&str>,
        nodes: &[Uuid],
    ) -> Result<Vec<PeriodRow>, StorageError>;
    async fn timeline_memories(
        &self,
        period: &str,
        nodes: &[Uuid],
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<TimelineRow>, StorageError>;
    async fn timeline_choices(&self, node: Option<Uuid>) -> Result<Vec<NodeRef>, StorageError>;
    /// Every live status record of a node and the nodes merged into it, in no particular order.
    async fn thread_statements(&self, node: Uuid) -> Result<Vec<LoggedChange>, StorageError>;
    async fn node_history(
        &self,
        node: Uuid,
        before: Option<&HistoryKey>,
        limit: u32,
    ) -> Result<NodeHistoryRows, StorageError>;
    async fn document_original(&self, id: Uuid) -> Result<Option<OriginalText>, StorageError>;
    async fn relation(&self, edge: Uuid) -> Result<Option<RelationRow>, StorageError>;
    async fn list_conversations(
        &self,
        at: &PageAt,
        limit: u32,
    ) -> Result<ListRows<ConversationRow>, StorageError>;
    async fn conversation(
        &self,
        id: Uuid,
    ) -> Result<Option<(ConversationRow, String)>, StorageError>;
    async fn tombstoned(&self, ids: &[Uuid]) -> Result<Vec<Uuid>, StorageError>;
    async fn purge_pending(&self) -> Result<bool, StorageError>;
    async fn purge_disk(&self) -> Result<Purge, StorageError>;
    async fn close(&self);
}

#[async_trait]
pub trait WriteTx: Send {
    async fn nodes_by_prefix(&mut self, prefix: &str) -> Result<Vec<NodeRef>, StorageError>;
    async fn self_node(&mut self) -> Result<Option<NodeRef>, StorageError>;
    async fn find_by_norm(
        &mut self,
        t: NodeType,
        norm: &str,
    ) -> Result<Option<NodeRef>, StorageError>;
    async fn node_summary(&mut self, id: Uuid) -> Result<Option<String>, StorageError>;
    async fn alias_norms(&mut self, node_id: Uuid) -> Result<Vec<String>, StorageError>;
    async fn insert_node(&mut self, n: &NewNode) -> Result<(), StorageError>;
    async fn set_node_name(
        &mut self,
        id: Uuid,
        name: &str,
        norm: &str,
        at_ms: i64,
    ) -> Result<(), StorageError>;
    async fn thread_statement(&mut self, id: Uuid)
    -> Result<Option<ThreadStatement>, StorageError>;
    async fn set_thread_statement(
        &mut self,
        id: Uuid,
        statement: ThreadStatement,
    ) -> Result<(), StorageError>;
    async fn set_node_summary(
        &mut self,
        id: Uuid,
        summary: &str,
        at_ms: i64,
    ) -> Result<(), StorageError>;
    async fn insert_alias(
        &mut self,
        node_id: Uuid,
        alias: &str,
        norm: &str,
        at_ms: i64,
    ) -> Result<bool, StorageError>;
    async fn document_exists(&mut self, id: Uuid) -> Result<bool, StorageError>;
    async fn insert_document(&mut self, d: &NewDocument) -> Result<(), StorageError>;
    async fn link_node_document(
        &mut self,
        node_id: Uuid,
        doc_id: Uuid,
        at_ms: i64,
    ) -> Result<bool, StorageError>;
    async fn edge_note(&mut self, id: Uuid) -> Result<Option<Option<String>>, StorageError>;
    async fn insert_edge(&mut self, e: &NewEdge) -> Result<(), StorageError>;
    async fn set_edge_note(&mut self, id: Uuid, note: &str, at_ms: i64)
    -> Result<(), StorageError>;
    async fn persona_row(&mut self, s: PersonaSection) -> Result<Option<PersonaRow>, StorageError>;
    async fn put_persona(&mut self, row: &PersonaRow) -> Result<(), StorageError>;
    async fn insert_original(&mut self, o: &NewOriginal) -> Result<(), StorageError>;
    async fn insert_blob(&mut self, b: &NewBlob) -> Result<(), StorageError>;
    async fn insert_attachment(&mut self, a: &NewAttachment) -> Result<(), StorageError>;
    async fn insert_conversation(&mut self, c: &NewConversation) -> Result<(), StorageError>;
    async fn change_exists(&mut self, entity_id: Uuid) -> Result<bool, StorageError>;
    async fn table_counts(&mut self) -> Result<TableCounts, StorageError>;
    async fn append_change(&mut self, c: &ChangeRecord) -> Result<(), StorageError>;
    async fn append_applied(&mut self, c: &ChangeRecord, scrub: bool)
    -> Result<bool, StorageError>;
    async fn scrub_changes(&mut self, entity_id: Uuid) -> Result<u64, StorageError>;
    async fn edge_origin(&mut self, edge_id: Uuid) -> Result<Option<EdgeOrigin>, StorageError>;
    async fn group_changes(&mut self, members: &[Uuid]) -> Result<Vec<ChangeRecord>, StorageError>;
    async fn merge_links(&mut self) -> Result<Vec<(Uuid, Uuid)>, StorageError>;
    async fn member_rows(&mut self, ids: &[Uuid]) -> Result<Vec<MemberRow>, StorageError>;
    async fn claim(
        &mut self,
        key: Uuid,
        f: StampField,
        s: &Stamp,
        r: StampRule,
    ) -> Result<bool, StorageError>;
    async fn is_tombstoned(&mut self, id: Uuid) -> Result<bool, StorageError>;
    async fn add_tombstone(&mut self, id: Uuid) -> Result<(), StorageError>;
    async fn resolve_node(&mut self, id: Uuid) -> Result<Uuid, StorageError>;
    async fn node_exists(&mut self, id: Uuid) -> Result<bool, StorageError>;
    async fn node_key(&mut self, id: Uuid) -> Result<Option<NodeKey>, StorageError>;
    async fn group_members(&mut self, key: &NodeKey) -> Result<Vec<Uuid>, StorageError>;
    async fn set_survivor(
        &mut self,
        survivor: Uuid,
        members: &[Uuid],
        at_ms: i64,
    ) -> Result<(), StorageError>;
    async fn clear_group_state(&mut self, members: &[Uuid]) -> Result<(), StorageError>;
    async fn delete_node(&mut self, id: Uuid) -> Result<(), StorageError>;
    async fn delete_document(&mut self, id: Uuid) -> Result<(), StorageError>;
    async fn incident_edges(&mut self, node: Uuid) -> Result<Vec<Uuid>, StorageError>;
    async fn attachment_blobs(&mut self, owner: Uuid) -> Result<Vec<String>, StorageError>;
    async fn conversation_blobs(&mut self, id: Uuid) -> Result<Vec<String>, StorageError>;
    async fn delete_conversation(&mut self, id: Uuid) -> Result<(), StorageError>;
    async fn kill_blob(&mut self, sha256: &str) -> Result<(), StorageError>;
    async fn request_purge(&mut self) -> Result<(), StorageError>;
    async fn upsert_alias(
        &mut self,
        node_id: Uuid,
        alias: &str,
        norm: &str,
        at_ms: i64,
    ) -> Result<(), StorageError>;
    async fn put_edge(&mut self, e: &NewEdge, replace_meta: bool) -> Result<(), StorageError>;
    async fn put_document(&mut self, d: &NewDocument) -> Result<(), StorageError>;
    async fn put_original(&mut self, o: &NewOriginal) -> Result<(), StorageError>;
    async fn put_blob(&mut self, b: &NewBlob) -> Result<(), StorageError>;
    async fn upsert_attachment(&mut self, a: &NewAttachment) -> Result<(), StorageError>;
    async fn put_conversation(&mut self, c: &NewConversation) -> Result<(), StorageError>;
    async fn set_pull_cursor(&mut self, cursor: i64) -> Result<(), StorageError>;
    async fn commit(self: Box<Self>) -> Result<(), StorageError>;
}
