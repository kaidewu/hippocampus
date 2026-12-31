#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hippocampus::domain::{Change, ChangeRecord, Hlc};
use hippocampus::schemas::{PersonaOutcome, RememberInput, RememberOutcome, UpdatePersonaInput};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{LoggedChange, Storage};
use hippocampus::sync::{ApplyError, ApplyReport};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use uuid::Uuid;

pub struct Replica {
    pub dir: TempDir,
    pub path: PathBuf,
    pub storage: Arc<SqliteStorage>,
    pub memory: Arc<MemoryService>,
}

impl Replica {
    pub async fn open() -> Self {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("h.db");
        let storage = Arc::new(SqliteStorage::open(&path).await.unwrap());
        let memory = Arc::new(
            MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
                .await
                .unwrap(),
        );
        Self {
            dir,
            path,
            storage,
            memory,
        }
    }

    pub async fn remember(&self, input: serde_json::Value) -> RememberOutcome {
        let input: RememberInput = serde_json::from_value(input).unwrap();
        self.memory.remember(input, "test").await.unwrap()
    }

    pub async fn persona(&self, section: &str, content: &str, base_rev: &str) -> PersonaOutcome {
        let input = UpdatePersonaInput {
            section: section.to_owned(),
            content: content.to_owned(),
            base_rev: base_rev.to_owned(),
        };
        self.memory.update_persona(input, "test").await.unwrap()
    }

    pub async fn log_after(&self, seq: i64) -> Vec<LoggedChange> {
        self.storage.changes_after(seq, 100_000).await.unwrap()
    }

    pub async fn apply(&self, c: &[ChangeRecord]) -> Result<ApplyReport, ApplyError> {
        self.memory.apply(c).await
    }

    pub async fn pool(&self) -> SqlitePool {
        SqlitePool::connect_with(SqliteConnectOptions::new().filename(&self.path))
            .await
            .unwrap()
    }

    pub async fn dump(&self) -> String {
        dump_path(&self.path).await
    }
}

pub async fn dump_path(path: &Path) -> String {
    let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(path))
        .await
        .unwrap();
    let mut out = String::new();
    for (name, sql) in DUMP {
        out.push_str(&format!("[{name}]\n"));
        let rows: Vec<String> = sqlx::query_scalar(sql).fetch_all(&pool).await.unwrap();
        for row in rows {
            out.push_str(&row);
            out.push('\n');
        }
    }
    pool.close().await;
    out
}

pub fn rec(n: u128, device: &str, ms: u64, counter: u16, change: Change) -> ChangeRecord {
    ChangeRecord {
        change_id: Uuid::from_u128(n),
        device_id: device.to_owned(),
        hlc: Hlc { ms, counter },
        change,
    }
}

pub fn interleavings(a: usize, b: usize, sample: usize, seed: u64) -> Vec<Vec<bool>> {
    let mut out = vec![
        [vec![true; a], vec![false; b]].concat(),
        [vec![false; b], vec![true; a]].concat(),
    ];
    let mut state = seed | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut attempts = 0;
    while out.len() < sample + 2 && attempts < sample * 100 {
        attempts += 1;
        let mut pick = [vec![true; a], vec![false; b]].concat();
        for i in (1..pick.len()).rev() {
            pick.swap(i, (next() % (i as u64 + 1)) as usize);
        }
        if !out.contains(&pick) {
            out.push(pick);
        }
    }
    out
}

const DUMP: [(&str, &str); 16] = [
    (
        "nodes",
        "SELECT quote(id) || quote(handle) || quote(type) || quote(name) || quote(name_norm) \
         || quote(summary) || quote(thread_status) || quote(thread_stated_at) || quote(created_at) || (deleted_at IS NOT NULL) FROM nodes ORDER BY id",
    ),
    (
        "node_aliases",
        "SELECT quote(node_id) || quote(alias_norm) || quote(alias) FROM node_aliases \
         ORDER BY node_id, alias_norm",
    ),
    (
        "documents",
        "SELECT quote(id) || quote(handle) || quote(kind) || quote(author) || quote(client) \
         || quote(lang) || quote(text) || quote(text_hash) || quote(occurred_at) \
         || quote(created_at) FROM documents ORDER BY id",
    ),
    (
        "node_documents",
        "SELECT quote(node_id) || quote(document_id) FROM node_documents \
         ORDER BY node_id, document_id",
    ),
    (
        "edges",
        "SELECT quote(id) || quote(src_id) || quote(dst_id) || quote(type) || quote(note) \
         || quote(source_doc_id) || quote(created_at) FROM edges ORDER BY id",
    ),
    (
        "persona",
        "SELECT quote(key) || quote(content) || quote(updated_by) || quote(updated_hlc) \
         FROM persona ORDER BY key",
    ),
    (
        "originals",
        "SELECT quote(entity_id) || quote(field) || quote(entity) || quote(lang) || quote(text) \
         || quote(created_at) FROM originals ORDER BY entity_id, field",
    ),
    (
        "blobs",
        "SELECT quote(sha256) || quote(mime) || quote(size) || quote(created_at) FROM blobs \
         ORDER BY sha256",
    ),
    (
        "attachments",
        "SELECT quote(owner_id) || quote(blob_sha256) || quote(owner) || quote(caption) \
         || quote(created_at) FROM attachments ORDER BY owner_id, blob_sha256",
    ),
    (
        "conversations",
        "SELECT quote(id) || quote(client) || quote(external_id) || quote(title) || quote(text) \
         || quote(project) || quote(started_at) || quote(ended_at) || quote(msg_count) \
         || quote(raw_sha256) || quote(created_at) FROM conversations ORDER BY id",
    ),
    (
        "node_redirects",
        "SELECT quote(loser_id) || quote(survivor_id) FROM node_redirects ORDER BY loser_id",
    ),
    (
        "tombstones",
        "SELECT quote(entity_id) FROM tombstones ORDER BY entity_id",
    ),
    (
        "stamps",
        "SELECT quote(key) || quote(field) || quote(hlc) || quote(device_id) FROM stamps \
         ORDER BY key, field",
    ),
    (
        "changes",
        "SELECT quote(change_id) || quote(device_id) || quote(hlc) || quote(entity) \
         || quote(entity_id) || quote(op) || quote(payload) FROM changes ORDER BY change_id",
    ),
    (
        "node_fts",
        "SELECT quote(node_id) || quote(name) || quote(aliases) || quote(summary) FROM node_fts \
         ORDER BY node_id",
    ),
    (
        "doc_fts",
        "SELECT quote(doc_id) || quote(text) FROM doc_fts ORDER BY doc_id",
    ),
];
