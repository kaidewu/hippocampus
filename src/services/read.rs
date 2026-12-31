use std::time::Instant;

use super::forget::reject_forgotten;
use super::memory::{Candidate, MemoryService, Pick, ServiceError, field_error, pick};
use crate::domain::validate::check_offset;
use crate::domain::{
    ErrorCode, HandleKind, Hlc, Issue, PersonaSection, ThreadStatement, parse_handle,
};
use crate::schemas::{
    CardDoc, CardEdge, DocumentPage, LinkDir, NodeCard, PageNode, PersonaPage, ReadInput,
    ReadOutput,
};
use crate::storage::{DocRef, EdgeDir, EdgeRow, NodeRef, Storage, StorageError};

pub const PAGE_CHARS: usize = 20_000;
const FIRST_LINE_CHARS: usize = 120;

pub(super) fn invalid(path: &str, issue: Issue) -> ServiceError {
    ServiceError::Invalid(vec![field_error(path, issue)])
}

pub(super) fn node_label(n: &NodeRef) -> String {
    format!("{} [{}]", n.name, n.node_type)
}

fn split_head(mut v: Vec<String>) -> Result<(String, Vec<String>), StorageError> {
    if v.is_empty() {
        return Err(StorageError::Corrupt("missing handle"));
    }
    let head = v.remove(0);
    Ok((head, v))
}

pub(super) fn first_line(s: &str) -> String {
    let line = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    if line.chars().count() <= FIRST_LINE_CHARS {
        return line.to_owned();
    }
    let cut: String = line.chars().take(FIRST_LINE_CHARS).collect();
    format!("{cut}…")
}

pub(super) async fn resolve_node(
    storage: &dyn Storage,
    given: &str,
    key: &str,
) -> Result<NodeRef, ServiceError> {
    let rows = storage.nodes_by_prefix(key).await?;
    if rows.is_empty() {
        reject_forgotten(storage, HandleKind::Node, given, key).await?;
    }
    let cands: Vec<Candidate> = rows
        .iter()
        .map(|n| Candidate {
            key: n.handle_key.clone(),
            label: node_label(n),
        })
        .collect();
    match pick(storage, HandleKind::Node, given, &cands).await? {
        Pick::One(i) => rows
            .into_iter()
            .nth(i)
            .ok_or(ServiceError::Storage(StorageError::Corrupt("pick index"))),
        Pick::Bad(issue) => Err(invalid("handle", issue)),
    }
}

pub(super) async fn resolve_document(
    storage: &dyn Storage,
    given: &str,
    key: &str,
) -> Result<DocRef, ServiceError> {
    let rows = storage.documents_by_prefix(key).await?;
    if rows.is_empty() {
        reject_forgotten(storage, HandleKind::Document, given, key).await?;
    }
    let cands: Vec<Candidate> = rows
        .iter()
        .map(|d| Candidate {
            key: d.handle_key.clone(),
            label: format!("{} {}", d.date_label, d.kind),
        })
        .collect();
    match pick(storage, HandleKind::Document, given, &cands).await? {
        Pick::One(i) => rows
            .into_iter()
            .nth(i)
            .ok_or(ServiceError::Storage(StorageError::Corrupt("pick index"))),
        Pick::Bad(issue) => Err(invalid("handle", issue)),
    }
}

pub(super) async fn card_edges(
    storage: &dyn Storage,
    mut edges: Vec<EdgeRow>,
) -> Result<Vec<CardEdge>, StorageError> {
    edges.sort_by_cached_key(|e| {
        (
            e.dir == EdgeDir::In,
            e.edge_type.clone(),
            e.other.name.clone(),
        )
    });
    let keys: Vec<String> = edges.iter().map(|e| e.other.handle_key.clone()).collect();
    let handles = storage.shortest_handles(HandleKind::Node, &keys).await?;
    Ok(edges
        .into_iter()
        .zip(handles)
        .map(|(e, h)| CardEdge {
            dir: match e.dir {
                EdgeDir::Out => LinkDir::Out,
                EdgeDir::In => LinkDir::In,
            },
            edge_type: e.edge_type,
            other_handle: h,
            other_name: e.other.name,
            other_type: e.other.node_type,
            note: e.note,
        })
        .collect())
}

impl MemoryService {
    pub async fn read(&self, input: ReadInput) -> Result<ReadOutput, ServiceError> {
        let started = Instant::now();
        let persona_key = input.handle.trim().to_lowercase();
        let (kind, out) = if let Some(key) = persona_key.strip_prefix("p:") {
            ("persona", self.read_persona(&input.handle, key).await)
        } else {
            match parse_handle(&input.handle) {
                Ok((HandleKind::Node, key)) => ("node", self.read_node(&input.handle, &key).await),
                Ok((HandleKind::Document, key)) => (
                    "document",
                    self.read_document(&input.handle, &key, input.offset.unwrap_or(0))
                        .await,
                ),
                Err(issue) => ("none", Err(invalid("handle", issue))),
            }
        };
        let result = match &out {
            Ok(_) => "ok",
            Err(ServiceError::Storage(_)) => "error",
            Err(ServiceError::Invalid(issues)) => match issues.first().map(|i| i.code) {
                Some(ErrorCode::UnknownHandle) => "unknown",
                Some(ErrorCode::AmbiguousHandle) => "ambiguous",
                Some(ErrorCode::Forgotten) => "forgotten",
                _ => "invalid",
            },
        };
        tracing::info!(
            kind,
            result,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "read"
        );
        out
    }

    async fn read_persona(&self, given: &str, key: &str) -> Result<ReadOutput, ServiceError> {
        let section = key.parse::<PersonaSection>().map_err(|_| {
            invalid(
                "handle",
                Issue::new(
                    ErrorCode::UnknownSection,
                    format!("{given:?} is not a persona section such as p:identity"),
                ),
            )
        })?;
        let row = self.storage.persona_section(section).await?;
        Ok(ReadOutput::Persona(PersonaPage {
            section,
            rev: row.as_ref().map_or(Hlc::ZERO, |r| r.rev).encode(),
            content: row.map(|r| r.content),
        }))
    }

    pub(super) async fn node_target(
        &self,
        given: &str,
        key: &str,
    ) -> Result<NodeRef, ServiceError> {
        resolve_node(self.storage.as_ref(), given, key).await
    }

    async fn read_node(&self, given: &str, key: &str) -> Result<ReadOutput, ServiceError> {
        let id = self.node_target(given, key).await?.id;
        let card = self.storage.node_card(id).await?.ok_or_else(|| {
            invalid(
                "handle",
                Issue::new(ErrorCode::UnknownHandle, format!("{given} matches nothing")),
            )
        })?;
        let edges = card_edges(self.storage.as_ref(), card.edges).await?;
        let (node_handle, _) = split_head(
            self.storage
                .shortest_handles(
                    HandleKind::Node,
                    std::slice::from_ref(&card.node.handle_key),
                )
                .await?,
        )?;
        let doc_keys: Vec<String> = card.docs.iter().map(|d| d.doc.handle_key.clone()).collect();
        let doc_handles = self
            .storage
            .shortest_handles(HandleKind::Document, &doc_keys)
            .await?;
        Ok(ReadOutput::Node(NodeCard {
            handle: node_handle,
            name: card.node.name,
            node_type: card.node.node_type,
            aliases: card.aliases,
            summary: card.summary,
            closed_on: card.statement.as_ref().and_then(ThreadStatement::closed_on),
            edges,
            docs: card
                .docs
                .into_iter()
                .zip(doc_handles)
                .map(|(d, h)| CardDoc {
                    handle: h,
                    date: d.doc.date_label,
                    kind: d.doc.kind,
                    first_line: first_line(&d.first_line),
                })
                .collect(),
        }))
    }
}

impl MemoryService {
    async fn read_document(
        &self,
        given: &str,
        key: &str,
        offset: u32,
    ) -> Result<ReadOutput, ServiceError> {
        let id = resolve_document(self.storage.as_ref(), given, key)
            .await?
            .id;
        let doc = self.storage.document(id).await?.ok_or_else(|| {
            invalid(
                "handle",
                Issue::new(ErrorCode::UnknownHandle, format!("{given} matches nothing")),
            )
        })?;
        let total = doc.text.chars().count();
        check_offset(offset as usize, total).map_err(|i| invalid("offset", i))?;
        let start = offset as usize;
        let end = (start + PAGE_CHARS).min(total);
        let text: String = doc.text.chars().skip(start).take(end - start).collect();
        let nodes = self.storage.document_nodes(id).await?;
        let node_keys: Vec<String> = nodes.iter().map(|n| n.handle_key.clone()).collect();
        let node_handles = self
            .storage
            .shortest_handles(HandleKind::Node, &node_keys)
            .await?;
        let (handle, _) = split_head(
            self.storage
                .shortest_handles(
                    HandleKind::Document,
                    std::slice::from_ref(&doc.doc.handle_key),
                )
                .await?,
        )?;
        Ok(ReadOutput::Document(DocumentPage {
            handle,
            date: doc.doc.date_label,
            kind: doc.doc.kind,
            lang: doc.lang,
            author: doc.author,
            client: doc.client,
            nodes: nodes
                .into_iter()
                .zip(node_handles)
                .map(|(n, h)| PageNode {
                    handle: h,
                    name: n.name,
                })
                .collect(),
            start: start as u32,
            end: end as u32,
            total: total as u32,
            next_offset: (end < total).then_some(end as u32),
            text,
        }))
    }
}
