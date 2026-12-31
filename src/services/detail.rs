use std::collections::HashMap;
use std::time::Instant;

use uuid::Uuid;

use super::library::{LibraryService, log};
use super::memory::ServiceError;
use super::read::{card_edges, invalid, resolve_document, resolve_node};
use crate::domain::change::{EdgeCreate, OriginalSet};
use crate::domain::{
    Change, ErrorCode, HandleKind, Issue, NodeType, ThreadStatement, ThreadStatus, handle_key,
    parse_handle,
};
use crate::schemas::library::{LibraryDoc, ListPage};
use crate::schemas::{
    DocOriginal, DocumentDetail, DocumentRef, EntityRef, HistoryEntry, HistoryEvent, HistoryPage,
    LinkDir, NodeDetail, history_cursor,
};
use crate::storage::{
    DateSort, DocListFilter, HistoryKey, LoggedChange, NodeRef, PageAt, PageKey, Storage,
    StorageError,
};

const HISTORY_PAGE: u32 = 50;

#[derive(Default)]
pub(super) struct Refs {
    pub(super) nodes: HashMap<Uuid, EntityRef>,
    pub(super) docs: HashMap<Uuid, DocumentRef>,
}

fn unknown(given: &str) -> ServiceError {
    invalid(
        "handle",
        Issue::new(ErrorCode::UnknownHandle, format!("{given} matches nothing")),
    )
}

pub(super) fn key_of(given: &str, kind: HandleKind) -> Result<String, ServiceError> {
    match parse_handle(given) {
        Ok((k, key)) if k == kind => Ok(key),
        Ok(_) => Err(invalid(
            "handle",
            Issue::new(ErrorCode::InvalidHandle, "wrong handle kind"),
        )),
        Err(issue) => Err(invalid("handle", issue)),
    }
}

fn edge_side(e: &EdgeCreate, group: &[Uuid]) -> (LinkDir, Uuid) {
    if group.contains(&e.src_id) {
        (LinkDir::Out, e.dst_id)
    } else {
        (LinkDir::In, e.src_id)
    }
}

fn history_event(change: &Change, group: &[Uuid], refs: &Refs) -> Option<HistoryEvent> {
    Some(match change {
        Change::NodeCreate(_, c) => HistoryEvent::Created {
            name: c.name.clone(),
            node_type: c.node_type,
            summary: c.summary.clone(),
            created_at: c.created_at,
        },
        Change::NodeUpdate(_, u) => HistoryEvent::SummarySet {
            summary: u.set.summary.clone()?,
        },
        Change::NodeAddAlias(_, a) => HistoryEvent::AliasAdded {
            alias: a.alias.clone(),
        },
        Change::NodeMerge(..) => HistoryEvent::Merged,
        Change::NodeDocumentAdd(_, d) => HistoryEvent::DocumentLinked {
            document: refs.docs.get(&d.document_id).cloned(),
        },
        Change::EdgeCreate(_, e) => {
            let (dir, other) = edge_side(e, group);
            HistoryEvent::LinkCreated {
                dir,
                edge_type: e.edge_type.as_str().to_owned(),
                other: refs.nodes.get(&other).cloned(),
                note: e.note.clone(),
            }
        }
        Change::EdgeUpdate(_, u) => HistoryEvent::LinkNoteSet {
            note: u.set.note.clone()?,
        },
        Change::OriginalSet(_, OriginalSet { field, lang, .. }) => HistoryEvent::OriginalSet {
            field: *field,
            lang: lang.as_str().to_owned(),
        },
        Change::AttachmentAdd(..) => HistoryEvent::AttachmentAdded,
        _ => return None,
    })
}

/// Keyed by `seq`. An `open` that does not follow a `closed` only confirms the thread.
fn thread_events(mut statements: Vec<LoggedChange>) -> HashMap<i64, HistoryEvent> {
    statements.sort_by(|a, b| {
        (a.record.hlc, &a.record.device_id).cmp(&(b.record.hlc, &b.record.device_id))
    });
    let mut events = HashMap::new();
    let mut closed = false;
    for c in statements {
        let Change::NodeUpdate(_, u) = &c.record.change else {
            continue;
        };
        let Some(status) = u.set.status else {
            continue;
        };
        if status == ThreadStatus::Closed {
            events.insert(c.seq, HistoryEvent::Closed);
        } else if closed {
            events.insert(c.seq, HistoryEvent::Reopened);
        }
        closed = status == ThreadStatus::Closed;
    }
    events
}

async fn resolve_refs(
    storage: &dyn Storage,
    changes: &[Change],
    group: &[Uuid],
) -> Result<Refs, StorageError> {
    let (mut node_ids, mut doc_ids) = (Vec::<Uuid>::new(), Vec::<Uuid>::new());
    for change in changes {
        match change {
            Change::EdgeCreate(_, e) => node_ids.push(edge_side(e, group).1),
            Change::NodeDocumentAdd(_, d) => doc_ids.push(d.document_id),
            _ => {}
        }
    }
    refs_for(storage, node_ids, doc_ids).await
}

pub(super) async fn refs_for(
    storage: &dyn Storage,
    mut node_ids: Vec<Uuid>,
    mut doc_ids: Vec<Uuid>,
) -> Result<Refs, StorageError> {
    node_ids.sort_unstable();
    node_ids.dedup();
    doc_ids.sort_unstable();
    doc_ids.dedup();
    let mut refs = Refs::default();
    let mut found: Vec<(Uuid, NodeRef)> = Vec::new();
    for id in node_ids {
        if let Some(n) = storage
            .nodes_by_prefix(&handle_key(&id))
            .await?
            .into_iter()
            .next()
        {
            found.push((id, n));
        }
    }
    let keys: Vec<String> = found.iter().map(|(_, n)| n.handle_key.clone()).collect();
    let handles = storage.shortest_handles(HandleKind::Node, &keys).await?;
    for ((id, n), handle) in found.into_iter().zip(handles) {
        refs.nodes.insert(
            id,
            EntityRef {
                handle,
                name: n.name,
                node_type: n.node_type,
            },
        );
    }
    let mut docs = Vec::new();
    for id in doc_ids {
        if let Some(d) = storage
            .documents_by_prefix(&handle_key(&id))
            .await?
            .into_iter()
            .next()
        {
            docs.push((id, d));
        }
    }
    let keys: Vec<String> = docs.iter().map(|(_, d)| d.handle_key.clone()).collect();
    let handles = storage
        .shortest_handles(HandleKind::Document, &keys)
        .await?;
    for ((id, d), handle) in docs.into_iter().zip(handles) {
        refs.docs.insert(
            id,
            DocumentRef {
                handle,
                date: d.date_label,
                kind: d.kind,
            },
        );
    }
    Ok(refs)
}

impl LibraryService {
    pub async fn node(&self, given: &str) -> Result<NodeDetail, ServiceError> {
        let started = Instant::now();
        let key = key_of(given, HandleKind::Node)?;
        let storage = self.storage.as_ref();
        let node = resolve_node(storage, given, &key).await?;
        let card = storage
            .node_card(node.id)
            .await?
            .ok_or_else(|| unknown(given))?;
        let links = card_edges(storage, card.edges).await?;
        let handle = storage
            .shortest_handles(HandleKind::Node, std::slice::from_ref(&node.handle_key))
            .await?
            .pop()
            .ok_or(StorageError::Corrupt("missing handle"))?;
        let redirected_from = (!node.handle_key.starts_with(&key)).then(|| format!("n:{key}"));
        log("node", links.len(), 0, &PageAt::First, started);
        Ok(NodeDetail {
            handle,
            name: node.name,
            node_type: node.node_type,
            summary: card.summary,
            closed_on: card.statement.as_ref().and_then(ThreadStatement::closed_on),
            aliases: card.aliases,
            links,
            redirected_from,
        })
    }

    pub async fn node_documents(
        &self,
        given: &str,
        mut filter: DocListFilter,
        sort: DateSort,
        at: PageAt,
    ) -> Result<ListPage<LibraryDoc>, ServiceError> {
        let started = Instant::now();
        let key = key_of(given, HandleKind::Node)?;
        filter.node = Some(resolve_node(self.storage.as_ref(), given, &key).await?.id);
        let page = self.documents(filter, sort, at.clone()).await?;
        log("node_documents", page.items.len(), 0, &at, started);
        Ok(page)
    }

    pub async fn node_history(
        &self,
        given: &str,
        before: Option<HistoryKey>,
    ) -> Result<HistoryPage, ServiceError> {
        let started = Instant::now();
        let key = key_of(given, HandleKind::Node)?;
        let storage = self.storage.as_ref();
        let node = resolve_node(storage, given, &key).await?;
        let mut rows = storage
            .node_history(node.id, before.as_ref(), HISTORY_PAGE + 1)
            .await?;
        let more = rows.changes.len() > HISTORY_PAGE as usize;
        rows.changes.truncate(HISTORY_PAGE as usize);
        let next = more.then(|| rows.changes.last()).flatten().map(|c| {
            history_cursor(&HistoryKey {
                hlc: c.record.hlc,
                seq: c.seq,
            })
        });
        let changes: Vec<Change> = rows
            .changes
            .iter()
            .map(|c| c.record.change.clone())
            .collect();
        let refs = resolve_refs(storage, &changes, &rows.group).await?;
        let mut statements = if node.node_type == NodeType::OpenThread {
            thread_events(storage.thread_statements(node.id).await?)
        } else {
            HashMap::new()
        };
        let items: Vec<HistoryEntry> = rows
            .changes
            .iter()
            .filter_map(|c| {
                let event = statements
                    .remove(&c.seq)
                    .or_else(|| history_event(&c.record.change, &rows.group, &refs))?;
                Some(HistoryEntry {
                    at: c.record.hlc.ms as i64,
                    device: c.record.device_id.clone(),
                    merged: rows
                        .group
                        .iter()
                        .skip(1)
                        .any(|id| *id == c.record.change.entity_id()),
                    event,
                })
            })
            .collect();
        let at = before.map_or(PageAt::First, |_| {
            PageAt::After(PageKey {
                ms: 0,
                id: Uuid::nil(),
                text: None,
            })
        });
        log("node_history", items.len(), 0, &at, started);
        Ok(HistoryPage { items, next })
    }

    pub async fn document(&self, given: &str) -> Result<DocumentDetail, ServiceError> {
        let started = Instant::now();
        let key = key_of(given, HandleKind::Document)?;
        let storage = self.storage.as_ref();
        let id = resolve_document(storage, given, &key).await?.id;
        let doc = storage.document(id).await?.ok_or_else(|| unknown(given))?;
        let nodes = storage.document_nodes(id).await?;
        let original = storage.document_original(id).await?;
        let keys: Vec<String> = nodes.iter().map(|n| n.handle_key.clone()).collect();
        let node_handles = storage.shortest_handles(HandleKind::Node, &keys).await?;
        let handle = storage
            .shortest_handles(
                HandleKind::Document,
                std::slice::from_ref(&doc.doc.handle_key),
            )
            .await?
            .pop()
            .ok_or(StorageError::Corrupt("missing handle"))?;
        log("document", 1, 0, &PageAt::First, started);
        Ok(DocumentDetail {
            handle,
            date: doc.doc.date_label,
            occurred_at: doc.occurred_at,
            saved_at: doc.created_at,
            kind: doc.doc.kind,
            lang: doc.lang.as_str().to_owned(),
            author: doc.author,
            client: doc.client,
            text: doc.text,
            nodes: nodes
                .into_iter()
                .zip(node_handles)
                .map(|(n, handle)| EntityRef {
                    handle,
                    name: n.name,
                    node_type: n.node_type,
                })
                .collect(),
            original: original.map(|o| DocOriginal {
                lang: o.lang.as_str().to_owned(),
                text: o.text,
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::change::{
        AttachmentAdd, BlobCreate, EdgeFields, EdgeSet, NodeAddAlias, NodeCreate, NodeDocumentAdd,
        NodeFields, NodeMerge, NodeSet, PAYLOAD_V, REDACT_V, Redact, RedactTarget, STATUS_V,
        Scrubbed,
    };
    use crate::domain::{AttachmentOwner, EdgeType, LangTag, NodeType, OriginalEntity};
    use crate::domain::{ChangeRecord, Hlc};
    use crate::domain::{OriginalField, change::MarkerSet};

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn edge(src: Uuid, dst: Uuid) -> EdgeCreate {
        EdgeCreate {
            v: PAYLOAD_V,
            src_id: src,
            dst_id: dst,
            edge_type: EdgeType::new("knows").unwrap(),
            note: Some("invented note".into()),
            source_doc_id: None,
            created_at: 7,
        }
    }

    fn statement(seq: i64, ms: u64, device: &str, status: ThreadStatus) -> LoggedChange {
        LoggedChange {
            seq,
            record: ChangeRecord {
                change_id: id(seq as u128),
                device_id: device.into(),
                hlc: Hlc { ms, counter: 0 },
                change: Change::NodeUpdate(
                    id(1),
                    NodeSet {
                        v: STATUS_V,
                        set: NodeFields {
                            status: Some(status),
                            ..NodeFields::default()
                        },
                    },
                ),
            },
        }
    }

    #[test]
    fn thread_events_reads_the_whole_sequence() {
        use HistoryEvent::{Closed as C, Reopened as R};
        use ThreadStatus::{Closed, Open};
        let run = vec![
            statement(1, 1, "a", Closed),
            statement(2, 2, "a", Open),
            statement(3, 3, "a", Open),
            statement(4, 4, "a", Closed),
        ];
        let expected = HashMap::from([(1, C), (2, R), (4, C)]);
        assert_eq!(thread_events(run.clone()), expected);
        assert_eq!(thread_events(run.into_iter().rev().collect()), expected);
        assert!(thread_events(vec![statement(1, 1, "a", Open)]).is_empty());
        let twice = vec![statement(1, 1, "a", Closed), statement(2, 2, "a", Closed)];
        assert_eq!(thread_events(twice), HashMap::from([(1, C), (2, C)]));
        let tie = vec![statement(1, 5, "b", Closed), statement(2, 5, "a", Open)];
        assert_eq!(thread_events(tie), HashMap::from([(1, C)]));
    }

    #[test]
    fn history_event_maps_every_variant() {
        let (node, loser, other, doc) = (id(1), id(2), id(3), id(4));
        let group = [node, loser];
        let mut refs = Refs::default();
        let entity = EntityRef {
            handle: "n:other1".into(),
            name: "Bea".into(),
            node_type: NodeType::Person,
        };
        refs.nodes.insert(other, entity.clone());
        let map = |c: Change| history_event(&c, &group, &refs);
        let v = PAYLOAD_V;
        assert_eq!(
            map(Change::NodeCreate(
                node,
                NodeCreate {
                    v,
                    node_type: NodeType::Person,
                    name: "Alder".into(),
                    summary: None,
                    created_at: 5,
                }
            )),
            Some(HistoryEvent::Created {
                name: "Alder".into(),
                node_type: NodeType::Person,
                summary: None,
                created_at: 5,
            })
        );
        let set = |summary: Option<&str>| {
            Change::NodeUpdate(
                node,
                NodeSet {
                    v,
                    set: NodeFields {
                        name: None,
                        summary: summary.map(str::to_owned),
                        status: None,
                    },
                },
            )
        };
        assert_eq!(
            map(set(Some("s"))),
            Some(HistoryEvent::SummarySet {
                summary: "s".into()
            })
        );
        assert_eq!(map(set(None)), None);
        assert_eq!(
            map(Change::NodeAddAlias(
                node,
                NodeAddAlias {
                    v,
                    alias: "alder".into()
                }
            )),
            Some(HistoryEvent::AliasAdded {
                alias: "alder".into()
            })
        );
        assert_eq!(
            map(Change::NodeMerge(
                loser,
                NodeMerge {
                    v,
                    survivor_id: node
                }
            )),
            Some(HistoryEvent::Merged)
        );
        let link = Change::NodeDocumentAdd(
            node,
            NodeDocumentAdd {
                v,
                document_id: doc,
            },
        );
        assert_eq!(
            map(link.clone()),
            Some(HistoryEvent::DocumentLinked { document: None })
        );
        let shown = DocumentRef {
            handle: "d:doc111".into(),
            date: "2026-01-01".into(),
            kind: crate::domain::DocKind::Journal,
        };
        let mut with_doc = Refs::default();
        with_doc.docs.insert(doc, shown.clone());
        assert_eq!(
            history_event(&link, &group, &with_doc),
            Some(HistoryEvent::DocumentLinked {
                document: Some(shown)
            })
        );
        assert_eq!(
            map(Change::EdgeCreate(id(9), edge(node, other))),
            Some(HistoryEvent::LinkCreated {
                dir: LinkDir::Out,
                edge_type: "knows".into(),
                other: Some(entity),
                note: Some("invented note".into()),
            })
        );
        let note = |n: Option<&str>| {
            Change::EdgeUpdate(
                id(9),
                EdgeSet {
                    v,
                    set: EdgeFields {
                        note: n.map(str::to_owned),
                    },
                },
            )
        };
        assert_eq!(
            map(note(Some("n"))),
            Some(HistoryEvent::LinkNoteSet { note: "n".into() })
        );
        assert_eq!(map(note(None)), None);
        let original = crate::domain::change::OriginalSet {
            v,
            entity: OriginalEntity::Node,
            field: OriginalField::Summary,
            lang: LangTag::new("es").unwrap(),
            text: "texto".into(),
            created_at: 1,
        };
        assert_eq!(
            map(Change::OriginalSet(node, original)),
            Some(HistoryEvent::OriginalSet {
                field: OriginalField::Summary,
                lang: "es".into()
            })
        );
        let attach = AttachmentAdd {
            v,
            owner: AttachmentOwner::Node,
            blob_sha256: "0".repeat(64),
            caption: None,
            created_at: 1,
        };
        assert_eq!(
            map(Change::AttachmentAdd(node, attach)),
            Some(HistoryEvent::AttachmentAdded)
        );
        let skipped = [
            Change::Redact(
                node,
                Redact {
                    v: REDACT_V,
                    target: RedactTarget::Node,
                },
            ),
            Change::Scrubbed(
                node,
                Scrubbed {
                    entity: "node",
                    op: "create",
                },
            ),
            Change::MarkerSet(
                node,
                MarkerSet {
                    v,
                    name: "m".into(),
                    source_sha256: "0".repeat(64),
                },
            ),
            Change::BlobCreate(
                node,
                BlobCreate {
                    v,
                    sha256: "0".repeat(64),
                    mime: "image/png".into(),
                    size: 1,
                    created_at: 1,
                },
            ),
        ];
        for change in skipped {
            assert_eq!(map(change.clone()), None, "{change:?}");
        }
    }

    #[test]
    fn edge_direction_from_group() {
        let (node, loser, other) = (id(1), id(2), id(3));
        let group = [node, loser];
        assert_eq!(edge_side(&edge(node, other), &group), (LinkDir::Out, other));
        assert_eq!(edge_side(&edge(other, node), &group), (LinkDir::In, other));
        assert_eq!(
            edge_side(&edge(loser, other), &group),
            (LinkDir::Out, other)
        );
        assert_eq!(edge_side(&edge(other, loser), &group), (LinkDir::In, other));
    }
}
