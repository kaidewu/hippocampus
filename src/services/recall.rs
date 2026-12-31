use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Instant;

use tokio::sync::Mutex;
use uuid::Uuid;

use super::memory::{Candidate, Pick, ServiceError, field_error, now_ms, pick};
use super::semantic::SemanticService;
use crate::domain::types::{MAX_FOCUS, ThreadStatement};
use crate::domain::{ErrorCode, HandleKind, Issue, fold, parse_handle};
use crate::mcp::render_recall::{MORE_EXCERPT_CHARS, SUMMARY_CHARS, clip};
use crate::recall::EmbedKind;
use crate::recall::filter::SearchFilter;
use crate::recall::index::RecallIndex;
use crate::recall::score::{LEG_LIMIT, LegHits, Legs, Params, Ranked, rank, rank_filtered};
use crate::recall::text::{best_anchor, excerpt, query_terms};
use crate::schemas::{
    FieldError, RecallDoc, RecallInput, RecallLink, RecallNode, RecallOutput, SearchDoc,
    SearchFacets, SearchNode, SearchResponse, SemanticState,
};
use crate::storage::{DocumentRow, EdgeDir, NodeCardRows, Storage, StorageError};

const MAX_OUT_NODES: usize = 150;
const MAX_OUT_DOCS: usize = 100;
const WEB_MAX_NODES: usize = 50;
const WEB_MAX_DOCS: usize = 50;
const WEB_EXCERPT_CHARS: usize = 320;
// ponytail: covers the whole corpus today (~500 docs); a very selective filter on a corpus past
// ~5k docs can starve. Upgrade: push the predicate into the FTS SQL (reopens the issue 15 gate).
const WIDE_LEG_LIMIT: u32 = 10 * LEG_LIMIT;

pub struct Prepared {
    pub ix: Arc<RecallIndex>,
    pub pins: Vec<u32>,
    pub focus: Vec<u32>,
    pub fts: LegHits,
    pub vector: Option<LegHits>,
    pub semantic: SemanticState,
    pub best: HashMap<u32, (u32, u32)>,
    wide_fts_nodes: Option<Vec<u32>>,
    wide_vec_nodes: Option<Vec<u32>>,
    terms: Vec<String>,
    rebuilt: bool,
}

pub struct RecallService {
    storage: Arc<dyn Storage>,
    semantic: Arc<SemanticService>,
    index: RwLock<Arc<RecallIndex>>,
    rebuild: Mutex<()>,
}

async fn build_index(storage: &dyn Storage) -> Result<Arc<RecallIndex>, StorageError> {
    let started = Instant::now();
    let generation = storage.commit_generation();
    let rows = storage.recall_snapshot().await?;
    let (nodes, edges, docs) = (rows.nodes.len(), rows.edges.len(), rows.docs.len());
    let index = RecallIndex::build(rows, generation);
    tracing::info!(
        nodes,
        edges,
        docs,
        elapsed_ms = started.elapsed().as_millis() as u64,
        "recall index rebuilt"
    );
    Ok(Arc::new(index))
}

impl RecallService {
    pub async fn open(
        storage: Arc<dyn Storage>,
        semantic: Arc<SemanticService>,
    ) -> Result<Self, ServiceError> {
        let index = build_index(storage.as_ref()).await?;
        Ok(Self {
            storage,
            semantic,
            index: RwLock::new(index),
            rebuild: Mutex::new(()),
        })
    }

    fn snapshot(&self) -> Arc<RecallIndex> {
        self.index
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    async fn current(&self) -> Result<(Arc<RecallIndex>, bool), StorageError> {
        let idx = self.snapshot();
        if idx.generation == self.storage.commit_generation() {
            return Ok((idx, false));
        }
        let _one_at_a_time = self.rebuild.lock().await;
        let idx = self.snapshot();
        if idx.generation == self.storage.commit_generation() {
            return Ok((idx, false));
        }
        let fresh = build_index(self.storage.as_ref()).await?;
        *self.index.write().unwrap_or_else(PoisonError::into_inner) = fresh.clone();
        Ok((fresh, true))
    }

    async fn resolve_focus(&self, input: &RecallInput) -> Result<Vec<Uuid>, ServiceError> {
        let mut issues: Vec<FieldError> = input.check().err().unwrap_or_default();
        let mut ids = Vec::new();
        for (i, given) in input.focus.iter().take(MAX_FOCUS).enumerate() {
            let path = format!("focus[{i}]");
            let key = match parse_handle(given) {
                Ok((HandleKind::Node, key)) => key,
                Ok((HandleKind::Document, _)) => {
                    let issue = Issue::new(ErrorCode::InvalidHandle, "focus takes node handles");
                    issues.push(field_error(path, issue));
                    continue;
                }
                Err(issue) => {
                    issues.push(field_error(path, issue));
                    continue;
                }
            };
            let rows = self.storage.nodes_by_prefix(&key).await?;
            let cands: Vec<Candidate> = rows
                .iter()
                .map(|n| Candidate {
                    key: n.handle_key.clone(),
                    label: format!("{} [{}]", n.name, n.node_type),
                })
                .collect();
            match pick(self.storage.as_ref(), HandleKind::Node, given, &cands).await? {
                Pick::One(j) if !ids.contains(&rows[j].id) => ids.push(rows[j].id),
                Pick::One(_) => {}
                Pick::Bad(issue) => issues.push(field_error(path, issue)),
            }
        }
        if issues.is_empty() {
            Ok(ids)
        } else {
            Err(ServiceError::Invalid(issues))
        }
    }
}

fn node_out(card: &NodeCardRows, handle: String) -> RecallNode {
    RecallNode {
        handle,
        name: card.node.name.clone(),
        node_type: card.node.node_type,
        aliases: card.aliases.clone(),
        summary: card.summary.clone(),
        closed_on: card.statement.as_ref().and_then(ThreadStatement::closed_on),
    }
}

impl RecallService {
    pub async fn recall(&self, input: RecallInput) -> Result<RecallOutput, ServiceError> {
        self.recall_at(input, now_ms()).await
    }

    pub async fn prepare_at(&self, input: &RecallInput) -> Result<Prepared, ServiceError> {
        self.prepare_with(input, &SearchFilter::default()).await
    }

    async fn prepare_with(
        &self,
        input: &RecallInput,
        filter: &SearchFilter,
    ) -> Result<Prepared, ServiceError> {
        let doc_limit = if filter.filters_docs() {
            WIDE_LEG_LIMIT
        } else {
            LEG_LIMIT
        };
        let focus_ids = self.resolve_focus(input).await?;
        let (ix, rebuilt) = self.current().await?;
        let terms = query_terms(&input.query);
        let pins = ix.pins(&fold(&input.query));
        let focus: Vec<u32> = focus_ids.iter().filter_map(|i| ix.node_idx(*i)).collect();
        let state = self.semantic.state();
        let query_vec = async {
            match state {
                SemanticState::On => {
                    self.semantic
                        .embed(EmbedKind::Query, vec![input.query.clone()])
                        .await
                }
                _ => Ok(None),
            }
        };
        let wide_nodes = async {
            if filter.filters_nodes() {
                self.storage
                    .fts_nodes(&terms, WIDE_LEG_LIMIT)
                    .await
                    .map(Some)
            } else {
                Ok(None)
            }
        };
        let (fts_nodes, fts_docs, wide_nodes, query_vec) = tokio::join!(
            self.storage.fts_nodes(&terms, LEG_LIMIT),
            self.storage.fts_documents(&terms, doc_limit),
            wide_nodes,
            query_vec
        );
        let (fts_nodes, fts_docs) = (fts_nodes?, fts_docs?);
        let wide_fts_nodes = wide_nodes?.map(|ids| {
            ids.iter()
                .filter_map(|i| ix.node_idx(*i))
                .collect::<Vec<u32>>()
        });
        let mut wide_vec_nodes = None;
        let hits = LegHits {
            nodes: fts_nodes.iter().filter_map(|i| ix.node_idx(*i)).collect(),
            docs: fts_docs.iter().filter_map(|i| ix.doc_idx(*i)).collect(),
        };
        let mut semantic = state;
        let mut vector_hits = None;
        let mut best: HashMap<u32, (u32, u32)> = HashMap::new();
        match query_vec {
            Ok(Some(mut vecs)) if !vecs.is_empty() => {
                let q = vecs.swap_remove(0);
                let set = self.semantic.vectors();
                let doc_hits = set.top_docs(&q, doc_limit as usize);
                if filter.filters_nodes() {
                    wide_vec_nodes = Some(
                        set.top_nodes(&q, WIDE_LEG_LIMIT as usize)
                            .iter()
                            .filter_map(|(id, _)| ix.node_idx(*id))
                            .collect(),
                    );
                }
                let mut legs = LegHits {
                    nodes: set
                        .top_nodes(&q, LEG_LIMIT as usize)
                        .iter()
                        .filter_map(|(id, _)| ix.node_idx(*id))
                        .collect(),
                    docs: Vec::new(),
                };
                for h in &doc_hits {
                    if let Some(d) = ix.doc_idx(h.id) {
                        legs.docs.push(d);
                        best.insert(d, (h.start, h.end));
                    }
                }
                vector_hits = Some(legs);
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(kind = e.kind(), "query embedding failed");
                semantic = SemanticState::Off;
            }
        }
        Ok(Prepared {
            ix,
            pins,
            focus,
            fts: hits,
            vector: vector_hits,
            semantic,
            best,
            wide_fts_nodes,
            wide_vec_nodes,
            terms,
            rebuilt,
        })
    }

    pub async fn recall_at(
        &self,
        input: RecallInput,
        now: i64,
    ) -> Result<RecallOutput, ServiceError> {
        let started = Instant::now();
        let Prepared {
            ix,
            pins,
            focus,
            fts: hits,
            vector: vector_hits,
            semantic,
            best,
            terms,
            rebuilt,
            ..
        } = self.prepare_at(&input).await?;
        let ranked = rank(
            &ix,
            &pins,
            &focus,
            &hits,
            vector_hits.as_ref(),
            now,
            &Params::DEFAULT,
        );
        let beyond_caps = (ranked.nodes.len().saturating_sub(MAX_OUT_NODES)
            + ranked.docs.len().saturating_sub(MAX_OUT_DOCS)) as u32;

        let (cards, node_handles) = self.load_cards(&ix, &ranked, MAX_OUT_NODES).await?;
        let nodes: Vec<RecallNode> = cards
            .iter()
            .zip(&node_handles)
            .map(|(c, h)| node_out(c, h.clone()))
            .collect();
        let links = collect_links(&cards, &node_handles);
        let forced: BTreeSet<Uuid> = pins
            .iter()
            .chain(&focus)
            .map(|n| ix.nodes[*n as usize].id)
            .collect();
        let forced_nodes = cards.iter().filter(|c| forced.contains(&c.node.id)).count() as u32;

        let (rows, doc_handles) = self.load_docs(&ix, &ranked, MAX_OUT_DOCS).await?;
        let docs: Vec<RecallDoc> = rows
            .into_iter()
            .zip(doc_handles)
            .map(|((d, row), handle)| RecallDoc {
                handle,
                date: row.doc.date_label.clone(),
                kind: row.doc.kind,
                author: row.author,
                client: row.client,
                lang: row.lang.as_str().to_owned(),
                node_names: ix
                    .doc_nodes(d)
                    .iter()
                    .map(|n| ix.nodes[*n as usize].name.clone())
                    .collect(),
                anchor: match best.get(&d) {
                    Some((start, end)) => (start + end) / 2,
                    None => best_anchor(&row.text, &terms, MORE_EXCERPT_CHARS),
                },
                text: row.text,
            })
            .collect();

        tracing::info!(
            terms = terms.len(),
            pins = pins.len(),
            focus = focus.len(),
            fts_nodes = hits.nodes.len(),
            fts_docs = hits.docs.len(),
            semantic = semantic.as_str(),
            vec_nodes = vector_hits.as_ref().map_or(0, |v| v.nodes.len()),
            vec_docs = vector_hits.as_ref().map_or(0, |v| v.docs.len()),
            nodes = nodes.len(),
            docs = docs.len(),
            rebuilt,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "recall"
        );
        Ok(RecallOutput {
            max_chars: input.max_chars(),
            nodes,
            forced_nodes,
            links,
            docs,
            beyond_caps,
            semantic,
        })
    }
}

impl RecallService {
    pub async fn search(
        &self,
        query: &str,
        filter: &SearchFilter,
    ) -> Result<SearchResponse, ServiceError> {
        self.search_at(query, filter, now_ms()).await
    }

    pub async fn search_at(
        &self,
        query: &str,
        filter: &SearchFilter,
        now: i64,
    ) -> Result<SearchResponse, ServiceError> {
        let started = Instant::now();
        let input = RecallInput {
            query: query.to_owned(),
            focus: Vec::new(),
            max_chars: None,
        };
        let prepared = self.prepare_with(&input, filter).await?;
        let ix = &prepared.ix;
        let cap = LEG_LIMIT as usize;
        let docs_fts = prepared.fts.docs.iter().copied();
        let node_ok = |n: &u32| filter.node_ok(&ix.nodes[*n as usize]);
        let doc_ok = |d: &u32| filter.doc_ok(&ix.docs[*d as usize]);
        let cand_fts = LegHits {
            nodes: prepared
                .wide_fts_nodes
                .as_ref()
                .unwrap_or(&prepared.fts.nodes)
                .iter()
                .copied()
                .filter(node_ok)
                .take(cap)
                .collect(),
            docs: docs_fts.filter(doc_ok).take(cap).collect(),
        };
        let cand_vec = prepared.vector.as_ref().map(|v| LegHits {
            nodes: prepared
                .wide_vec_nodes
                .as_ref()
                .unwrap_or(&v.nodes)
                .iter()
                .copied()
                .filter(node_ok)
                .take(cap)
                .collect(),
            docs: v.docs.iter().copied().filter(doc_ok).take(cap).collect(),
        });
        let legs = Legs {
            seed_fts: &prepared.fts,
            seed_vector: prepared.vector.as_ref(),
            fts: &cand_fts,
            vector: cand_vec.as_ref(),
        };
        let ranked = rank_filtered(ix, &prepared.pins, &[], legs, now, &Params::DEFAULT, filter);
        let beyond_caps = (ranked.nodes.len().saturating_sub(WEB_MAX_NODES)
            + ranked.docs.len().saturating_sub(WEB_MAX_DOCS)) as u32;

        let (cards, handles) = self.load_cards(ix, &ranked, WEB_MAX_NODES).await?;
        let nodes: Vec<SearchNode> = cards
            .into_iter()
            .zip(handles)
            .map(|(c, handle)| SearchNode {
                handle,
                name: c.node.name,
                node_type: c.node.node_type,
                aliases: c.aliases,
                summary: c.summary.map(|s| clip(&s, SUMMARY_CHARS)),
            })
            .collect();
        let (rows, handles) = self.load_docs(ix, &ranked, WEB_MAX_DOCS).await?;
        let docs: Vec<SearchDoc> = rows
            .into_iter()
            .zip(handles)
            .map(|((d, row), handle)| {
                let anchor = match prepared.best.get(&d) {
                    Some((start, end)) => (start + end) / 2,
                    None => best_anchor(&row.text, &prepared.terms, WEB_EXCERPT_CHARS),
                };
                SearchDoc {
                    handle,
                    date: row.doc.date_label,
                    kind: row.doc.kind,
                    author: row.author,
                    client: row.client,
                    lang: row.lang.as_str().to_owned(),
                    node_names: ix
                        .doc_nodes(d)
                        .iter()
                        .map(|n| ix.nodes[*n as usize].name.clone())
                        .collect(),
                    excerpt: excerpt(&row.text, anchor, WEB_EXCERPT_CHARS),
                }
            })
            .collect();

        let active = [
            filter.node_type.is_some(),
            filter.from_ms.is_some() || filter.to_ms.is_some(),
            filter.lang.is_some(),
            filter.author.is_some(),
            filter.client.is_some(),
        ];
        tracing::info!(
            filters = active.iter().filter(|a| **a).count(),
            nodes = nodes.len(),
            docs = docs.len(),
            semantic = prepared.semantic.as_str(),
            rebuilt = prepared.rebuilt,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "search"
        );
        Ok(SearchResponse {
            nodes,
            docs,
            beyond_caps,
            semantic: prepared.semantic,
        })
    }

    pub async fn search_facets(&self) -> Result<SearchFacets, ServiceError> {
        let (ix, _) = self.current().await?;
        let mut clients = BTreeSet::new();
        let mut langs = BTreeSet::new();
        for d in &ix.docs {
            clients.insert(d.client.clone());
            langs.insert(d.lang.clone());
        }
        Ok(SearchFacets {
            clients: clients.into_iter().collect(),
            langs: langs.into_iter().collect(),
        })
    }
}

impl RecallService {
    async fn load_cards(
        &self,
        ix: &RecallIndex,
        ranked: &Ranked,
        max: usize,
    ) -> Result<(Vec<NodeCardRows>, Vec<String>), ServiceError> {
        let mut cards = Vec::new();
        for (n, _) in ranked.nodes.iter().take(max) {
            if let Some(card) = self.storage.node_card(ix.nodes[*n as usize].id).await? {
                cards.push(card);
            }
        }
        let keys: Vec<String> = cards.iter().map(|c| c.node.handle_key.clone()).collect();
        let handles = self
            .storage
            .shortest_handles(HandleKind::Node, &keys)
            .await?;
        Ok((cards, handles))
    }

    async fn load_docs(
        &self,
        ix: &RecallIndex,
        ranked: &Ranked,
        max: usize,
    ) -> Result<(Vec<(u32, DocumentRow)>, Vec<String>), ServiceError> {
        let mut rows = Vec::new();
        for (d, _) in ranked.docs.iter().take(max) {
            if let Some(row) = self.storage.document(ix.docs[*d as usize].doc.id).await? {
                rows.push((*d, row));
            }
        }
        let keys: Vec<String> = rows.iter().map(|(_, r)| r.doc.handle_key.clone()).collect();
        let handles = self
            .storage
            .shortest_handles(HandleKind::Document, &keys)
            .await?;
        Ok((rows, handles))
    }
}

fn collect_links(cards: &[NodeCardRows], handles: &[String]) -> Vec<RecallLink> {
    let by_id: HashMap<Uuid, usize> = cards
        .iter()
        .enumerate()
        .map(|(i, c)| (c.node.id, i))
        .collect();
    let mut links: Vec<(usize, usize, RecallLink)> = Vec::new();
    for (i, card) in cards.iter().enumerate() {
        for edge in card.edges.iter().filter(|e| e.dir == EdgeDir::Out) {
            let Some(&j) = by_id.get(&edge.other.id) else {
                continue;
            };
            links.push((
                i.max(j),
                i.min(j),
                RecallLink {
                    from_handle: handles[i].clone(),
                    from_name: card.node.name.clone(),
                    edge_type: edge.edge_type.clone(),
                    to_handle: handles[j].clone(),
                    to_name: edge.other.name.clone(),
                    note: edge.note.clone(),
                },
            ));
        }
    }
    links.sort_by(|a, b| (a.0, a.1, &a.2.edge_type).cmp(&(b.0, b.1, &b.2.edge_type)));
    links.into_iter().map(|l| l.2).collect()
}
