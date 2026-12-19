use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;
use tokio::time::{MissedTickBehavior, interval, sleep};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::semantic::{SemanticError, SemanticService};
use crate::domain::text_hash;
use crate::recall::EmbedKind;
use crate::recall::chunk::{Chunk, char_slice, chunk_document, node_text};
use crate::recall::vectors::VectorSet;
use crate::schemas::SemanticState;
use crate::storage::{ChunkVector, EmbedOwner, EmbedSources, OwnerVectors, Storage};

pub const INDEX_POLL: Duration = Duration::from_millis(500);
pub const INDEX_RETRY: Duration = Duration::from_secs(30);
pub const NODE_BATCH: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PassReport {
    pub nodes: u32,
    pub docs: u32,
    pub chunks: u32,
    pub dropped: u32,
    pub cancelled: bool,
}

pub struct Indexer {
    storage: Arc<dyn Storage>,
    semantic: Arc<SemanticService>,
    version: String,
}

struct Todo {
    nodes: Vec<(Uuid, String, String)>,
    docs: Vec<(Uuid, String)>,
    drop: Vec<Uuid>,
}

fn diff(sources: &EmbedSources, set: &VectorSet) -> Todo {
    let mut todo = Todo {
        nodes: Vec::new(),
        docs: Vec::new(),
        drop: Vec::new(),
    };
    for n in &sources.nodes {
        let text = node_text(n.node_type, &n.name, &n.aliases, n.summary.as_deref());
        let hash = text_hash(&text);
        if set.content_hash(EmbedOwner::Node, n.id) != Some(hash.as_str()) {
            todo.nodes.push((n.id, text, hash));
        }
    }
    for d in &sources.docs {
        if set.content_hash(EmbedOwner::Document, d.id) != Some(d.text_hash.as_str()) {
            todo.docs.push((d.id, d.text_hash.clone()));
        }
    }
    let live_nodes = sources.nodes.iter().map(|n| n.id);
    let live_docs = sources.docs.iter().map(|d| d.id);
    let live: std::collections::HashSet<Uuid> = live_nodes.chain(live_docs).collect();
    todo.drop = [EmbedOwner::Node, EmbedOwner::Document]
        .into_iter()
        .flat_map(|o| set.owners(o))
        .filter(|id| !live.contains(id))
        .collect();
    todo
}

impl Indexer {
    pub fn new(storage: Arc<dyn Storage>, semantic: Arc<SemanticService>, version: String) -> Self {
        Self {
            storage,
            semantic,
            version,
        }
    }

    pub async fn pass(&self, cancel: &CancellationToken) -> Result<PassReport, SemanticError> {
        let started = Instant::now();
        let mut report = PassReport::default();
        if self.semantic.state() == SemanticState::Off {
            return Ok(report);
        }
        let sources = self.storage.embed_sources().await?;
        let todo = diff(&sources, &self.semantic.vectors());
        if !todo.drop.is_empty() || self.semantic.state() == SemanticState::Pending {
            self.storage.prune_embeddings().await?;
            self.semantic.apply(Vec::new(), &todo.drop);
        }
        report.dropped = todo.drop.len() as u32;
        let done = self.embed_nodes(todo.nodes, cancel, &mut report).await?
            && self.embed_docs(todo.docs, cancel, &mut report).await?
            && !cancel.is_cancelled();
        report.cancelled = !done;
        if done {
            self.semantic.mark_ready();
        }
        tracing::info!(
            nodes = report.nodes,
            docs = report.docs,
            chunks = report.chunks,
            dropped = report.dropped,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "semantic index pass"
        );
        Ok(report)
    }

    async fn embed_one(&self, text: String) -> Result<Option<Vec<f32>>, SemanticError> {
        let vectors = self.semantic.embed(EmbedKind::Passage, vec![text]).await?;
        Ok(vectors.and_then(|v| v.into_iter().next()))
    }

    async fn embed_nodes(
        &self,
        todo: Vec<(Uuid, String, String)>,
        cancel: &CancellationToken,
        report: &mut PassReport,
    ) -> Result<bool, SemanticError> {
        for batch in todo.chunks(NODE_BATCH) {
            let mut rows = Vec::with_capacity(batch.len());
            for (id, text, hash) in batch {
                if cancel.is_cancelled() {
                    return Ok(false);
                }
                let Some(vector) = self.embed_one(text.clone()).await? else {
                    return Ok(false);
                };
                let end = text.chars().count() as u32;
                rows.push(OwnerVectors {
                    owner: EmbedOwner::Node,
                    id: *id,
                    content_hash: hash.clone(),
                    chunks: vec![ChunkVector {
                        start: 0,
                        end,
                        vector,
                    }],
                });
            }
            self.storage.put_embeddings(&self.version, &rows).await?;
            report.nodes += rows.len() as u32;
            self.semantic.apply(rows, &[]);
        }
        Ok(true)
    }
}

impl Indexer {
    async fn embed_docs(
        &self,
        todo: Vec<(Uuid, String)>,
        cancel: &CancellationToken,
        report: &mut PassReport,
    ) -> Result<bool, SemanticError> {
        for (id, hash) in todo {
            let Some(row) = self.storage.document(id).await? else {
                continue;
            };
            let spans: Vec<Chunk> = chunk_document(&row.text);
            let mut chunks = Vec::with_capacity(spans.len());
            for span in spans {
                if cancel.is_cancelled() {
                    return Ok(false);
                }
                let piece = char_slice(&row.text, span).to_owned();
                let Some(vector) = self.embed_one(piece).await? else {
                    return Ok(false);
                };
                chunks.push(ChunkVector {
                    start: span.start,
                    end: span.end,
                    vector,
                });
            }
            if chunks.is_empty() {
                continue;
            }
            report.chunks += chunks.len() as u32;
            let owner = OwnerVectors {
                owner: EmbedOwner::Document,
                id,
                content_hash: hash,
                chunks,
            };
            self.storage
                .put_embeddings(&self.version, std::slice::from_ref(&owner))
                .await?;
            report.docs += 1;
            self.semantic.apply(vec![owner], &[]);
        }
        Ok(true)
    }

    pub fn spawn(self, shutdown: CancellationToken) -> JoinHandle<()> {
        tokio::spawn(async move {
            let mut tick = interval(INDEX_POLL);
            tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
            let mut last_ok: Option<u64> = None;
            loop {
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    _ = tick.tick() => {}
                }
                let generation = self.storage.commit_generation();
                if last_ok == Some(generation) {
                    continue;
                }
                match self.pass(&shutdown).await {
                    Ok(report) if report.cancelled => return,
                    Ok(_) => last_ok = Some(generation),
                    Err(e) => {
                        tracing::warn!(kind = e.kind(), "semantic index pass failed");
                        tokio::select! {
                            () = shutdown.cancelled() => return,
                            () = sleep(INDEX_RETRY) => {}
                        }
                    }
                }
            }
        })
    }
}
