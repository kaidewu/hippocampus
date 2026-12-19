use std::collections::HashSet;
use std::time::Instant;

use uuid::Uuid;

use super::detail::{Refs, refs_for};
use super::library::{LibraryService, log};
use super::memory::ServiceError;
use crate::domain::types::{AttachmentOwner, OriginalEntity};
use crate::domain::{Change, Hlc};
use crate::schemas::{
    ActivityDevice, ActivityEntry, ActivityFacets, ActivityPage, ActivitySubject, history_cursor,
};
use crate::storage::{ActivityFilter, HistoryKey, LoggedChange, PageAt};

const ACTIVITY_PAGE: u32 = 50;

fn owner_ids(change: &Change, nodes: &mut Vec<Uuid>, docs: &mut Vec<Uuid>) {
    match change {
        Change::NodeCreate(id, _)
        | Change::NodeUpdate(id, _)
        | Change::NodeAddAlias(id, _)
        | Change::NodeMerge(id, _)
        | Change::NodeDocumentAdd(id, _) => nodes.push(*id),
        Change::DocumentCreate(id, _) => docs.push(*id),
        Change::EdgeCreate(_, e) => nodes.extend([e.src_id, e.dst_id]),
        Change::OriginalSet(id, o) => match o.entity {
            OriginalEntity::Node => nodes.push(*id),
            OriginalEntity::Document => docs.push(*id),
            OriginalEntity::Edge => {}
        },
        Change::AttachmentAdd(id, a) => match a.owner {
            AttachmentOwner::Node => nodes.push(*id),
            AttachmentOwner::Document => docs.push(*id),
        },
        _ => {}
    }
}

fn node_subject(id: &Uuid, refs: &Refs) -> Option<ActivitySubject> {
    refs.nodes
        .get(id)
        .map(|node| ActivitySubject::Node { node: node.clone() })
}

fn doc_subject(id: &Uuid, refs: &Refs) -> Option<ActivitySubject> {
    refs.docs.get(id).map(|document| ActivitySubject::Document {
        document: document.clone(),
    })
}

fn subject(change: &Change, refs: &Refs) -> (Option<ActivitySubject>, Option<String>) {
    match change {
        Change::NodeCreate(id, _)
        | Change::NodeUpdate(id, _)
        | Change::NodeAddAlias(id, _)
        | Change::NodeMerge(id, _)
        | Change::NodeDocumentAdd(id, _) => (node_subject(id, refs), None),
        Change::DocumentCreate(id, d) => (doc_subject(id, refs), Some(d.client.clone())),
        Change::EdgeCreate(_, e) => (
            Some(ActivitySubject::Link {
                edge_type: e.edge_type.as_str().to_owned(),
                src: refs.nodes.get(&e.src_id).cloned(),
                dst: refs.nodes.get(&e.dst_id).cloned(),
            }),
            None,
        ),
        Change::PersonaSet(_, p) => (
            Some(ActivitySubject::Persona { section: p.section }),
            Some(p.client.clone()),
        ),
        Change::OriginalSet(id, o) => match o.entity {
            OriginalEntity::Node => (node_subject(id, refs), None),
            OriginalEntity::Document => (doc_subject(id, refs), None),
            OriginalEntity::Edge => (None, None),
        },
        Change::AttachmentAdd(id, a) => match a.owner {
            AttachmentOwner::Node => (node_subject(id, refs), None),
            AttachmentOwner::Document => (doc_subject(id, refs), None),
        },
        Change::ConversationSet(id, c) => (
            Some(ActivitySubject::Conversation { id: *id }),
            Some(c.client.clone()),
        ),
        _ => (None, None),
    }
}

fn entry(c: &LoggedChange, refs: &Refs, dead: &HashSet<Uuid>) -> ActivityEntry {
    let change = &c.record.change;
    let forgotten = matches!(change, Change::Redact(..) | Change::Scrubbed(..))
        || dead.contains(&change.entity_id());
    let (subject, client) = if forgotten {
        (None, None)
    } else {
        subject(change, refs)
    };
    ActivityEntry {
        at: c.record.hlc.ms as i64,
        device: c.record.device_id.clone(),
        client,
        entity: change.entity().to_owned(),
        op: change.op().to_owned(),
        forgotten,
        subject,
    }
}

impl LibraryService {
    pub async fn activity(&self, filter: ActivityFilter) -> Result<ActivityPage, ServiceError> {
        let started = Instant::now();
        let storage = self.storage.as_ref();
        let mut rows = storage.activity(&filter, ACTIVITY_PAGE + 1).await?;
        let more = rows.len() > ACTIVITY_PAGE as usize;
        rows.truncate(ACTIVITY_PAGE as usize);
        let next = more.then(|| rows.last()).flatten().map(|c| {
            history_cursor(&HistoryKey {
                hlc: c.record.hlc,
                seq: c.seq,
            })
        });
        let ids: Vec<Uuid> = rows.iter().map(|c| c.record.change.entity_id()).collect();
        let dead: HashSet<Uuid> = storage.tombstoned(&ids).await?.into_iter().collect();
        let (mut nodes, mut docs) = (Vec::new(), Vec::new());
        for c in &rows {
            let change = &c.record.change;
            if !matches!(change, Change::Redact(..) | Change::Scrubbed(..))
                && !dead.contains(&change.entity_id())
            {
                owner_ids(change, &mut nodes, &mut docs);
            }
        }
        let refs = refs_for(storage, nodes, docs).await?;
        let items: Vec<ActivityEntry> = rows.iter().map(|c| entry(c, &refs, &dead)).collect();
        let filters = [&filter.entity, &filter.op, &filter.device, &filter.client]
            .iter()
            .filter(|f| f.is_some())
            .count()
            + usize::from(filter.from != Hlc::ZERO);
        log("activity", items.len(), filters, &PageAt::First, started);
        Ok(ActivityPage { items, next })
    }

    pub async fn activity_facets(&self) -> Result<ActivityFacets, ServiceError> {
        let rows = self.storage.activity_facets().await?;
        Ok(ActivityFacets {
            devices: rows
                .devices
                .into_iter()
                .map(|(id, name)| ActivityDevice { id, name })
                .collect(),
            clients: rows.clients,
        })
    }

    pub async fn changes_head(&self) -> Result<i64, ServiceError> {
        Ok(self.storage.changes_head().await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ChangeRecord, DocKind, NodeType};
    use crate::schemas::{DocumentRef, EntityRef};
    use serde_json::json;

    const CANARY: &str = "zq-canary-unit-9";

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn logged(entity: &str, op: &str, id: Uuid, payload: serde_json::Value) -> LoggedChange {
        let change = Change::from_parts(entity, op, id, &payload.to_string()).unwrap();
        LoggedChange {
            seq: 1,
            record: ChangeRecord {
                change_id: Uuid::from_u128(99),
                device_id: "laptop".into(),
                hlc: Hlc { ms: 5, counter: 0 },
                change,
            },
        }
    }

    fn refs() -> Refs {
        let mut refs = Refs::default();
        for (n, name) in [(1, "Alder"), (2, "Bea")] {
            refs.nodes.insert(
                id(n),
                EntityRef {
                    handle: format!("n:{n}"),
                    name: name.into(),
                    node_type: NodeType::Theme,
                },
            );
        }
        refs.docs.insert(
            id(3),
            DocumentRef {
                handle: "d:3".into(),
                date: "2026-01-01".into(),
                kind: DocKind::Journal,
            },
        );
        refs
    }

    fn run(c: &LoggedChange) -> ActivityEntry {
        entry(c, &refs(), &HashSet::new())
    }

    fn node_name(e: &ActivityEntry) -> Option<&str> {
        match &e.subject {
            Some(ActivitySubject::Node { node }) => Some(&node.name),
            _ => None,
        }
    }

    #[test]
    fn node_rows_resolve_current_name() {
        for (op, payload) in [
            (
                "create",
                json!({"v":1,"type":"Theme","name":CANARY,"summary":CANARY,"created_at":1}),
            ),
            ("update", json!({"v":1,"set":{"summary":CANARY}})),
            ("add_alias", json!({"v":1,"alias":CANARY})),
            ("merge", json!({"v":1,"survivor_id":id(2)})),
        ] {
            let e = run(&logged("node", op, id(1), payload));
            assert_eq!(node_name(&e), Some("Alder"), "{op}");
            assert_eq!((e.client.as_deref(), e.forgotten), (None, false));
            assert!(!serde_json::to_string(&e).unwrap().contains(CANARY), "{op}");
        }
        let e = run(&logged(
            "node_document",
            "add",
            id(1),
            json!({"v":1,"document_id":id(3)}),
        ));
        assert_eq!(node_name(&e), Some("Alder"));
    }

    #[test]
    fn document_persona_conversation_carry_client() {
        let doc = json!({"v":1,"kind":"journal","author":"user","client":"claude-code",
            "lang":"en","text":CANARY,"text_hash":"h","occurred_at":null,"created_at":1});
        let e = run(&logged("document", "create", id(3), doc));
        assert_eq!(e.client.as_deref(), Some("claude-code"));
        assert!(matches!(e.subject, Some(ActivitySubject::Document { .. })));
        let persona =
            json!({"v":1,"section":"identity","content":CANARY,"client":"desk-cli","base_rev":"r"});
        let e = run(&logged("persona", "set", id(7), persona));
        assert_eq!(e.client.as_deref(), Some("desk-cli"));
        assert!(matches!(e.subject, Some(ActivitySubject::Persona { .. })));
        let conv = json!({"v":1,"client":"claude-code","external_id":"x","title":CANARY,
            "text":CANARY,"project":null,"started_at":null,"ended_at":null,"msg_count":null,
            "raw_sha256":null,"created_at":1});
        let e = run(&logged("conversation", "set", id(8), conv));
        assert_eq!(e.client.as_deref(), Some("claude-code"));
        assert_eq!(e.subject, Some(ActivitySubject::Conversation { id: id(8) }));
        assert!(!serde_json::to_string(&e).unwrap().contains(CANARY));
    }

    #[test]
    fn edge_original_attachment_and_bare_rows() {
        let edge = json!({"v":1,"src_id":id(1),"dst_id":id(2),"type":"related_to",
            "note":CANARY,"source_doc_id":null,"created_at":1});
        let e = run(&logged("edge", "create", id(50), edge));
        let Some(ActivitySubject::Link {
            edge_type,
            src,
            dst,
        }) = &e.subject
        else {
            panic!("{e:?}");
        };
        assert_eq!(edge_type, "related_to");
        assert_eq!(src.as_ref().map(|n| n.name.as_str()), Some("Alder"));
        assert_eq!(dst.as_ref().map(|n| n.name.as_str()), Some("Bea"));
        assert!(!serde_json::to_string(&e).unwrap().contains(CANARY));

        let original = |entity: &str, owner: u128| {
            let p = json!({"v":1,"entity":entity,"field":"text","lang":"en","text":CANARY,"created_at":1});
            run(&logged("original", "set", id(owner), p))
        };
        assert_eq!(node_name(&original("node", 2)), Some("Bea"));
        assert!(matches!(
            original("document", 3).subject,
            Some(ActivitySubject::Document { .. })
        ));
        assert_eq!(original("edge", 50).subject, None);

        let attach = |owner: &str, who: u128| {
            let p = json!({"v":1,"owner":owner,"blob_sha256":"a","caption":CANARY,"created_at":1});
            run(&logged("attachment", "add", id(who), p))
        };
        assert_eq!(node_name(&attach("node", 1)), Some("Alder"));
        assert!(matches!(
            attach("document", 3).subject,
            Some(ActivitySubject::Document { .. })
        ));

        for (entity, op, p) in [
            ("edge", "update", json!({"v":1,"set":{"note":CANARY}})),
            (
                "marker",
                "set",
                json!({"v":1,"name":"m","source_sha256":"a"}),
            ),
            (
                "blob",
                "create",
                json!({"v":1,"sha256":"a","mime":"image/png","size":1,"created_at":1}),
            ),
        ] {
            let e = run(&logged(entity, op, id(60), p));
            assert_eq!((e.subject, e.client, e.forgotten), (None, None, false));
        }
    }

    #[test]
    fn forgotten_rows_hide_subject_and_client() {
        let redact = run(&logged(
            "document",
            "redact",
            id(3),
            json!({"v":2,"target":"document"}),
        ));
        assert_eq!(
            (redact.entity.as_str(), redact.op.as_str()),
            ("document", "redact")
        );
        assert!(redact.forgotten && redact.subject.is_none() && redact.client.is_none());

        let scrubbed = run(&logged("document", "create", id(3), json!(null)));
        assert!(scrubbed.forgotten && scrubbed.subject.is_none() && scrubbed.client.is_none());
        assert_eq!(
            (scrubbed.entity.as_str(), scrubbed.op.as_str()),
            ("document", "create")
        );

        let doc = json!({"v":1,"kind":"journal","author":"user","client":"claude-code",
            "lang":"en","text":"t","text_hash":"h","occurred_at":null,"created_at":1});
        let live = logged("document", "create", id(3), doc);
        let dead: HashSet<Uuid> = [id(3)].into();
        let e = entry(&live, &refs(), &dead);
        assert!(e.forgotten && e.subject.is_none() && e.client.is_none());
        assert_eq!((e.entity.as_str(), e.op.as_str()), ("document", "create"));
    }
}
