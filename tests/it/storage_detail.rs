use crate::common;

use std::sync::Arc;

use common::engines::{StorageAll, both_engines};
use hippocampus::domain::change::{
    NodeAddAlias, NodeFields, NodeSet, PAYLOAD_V, STATUS_V, Scrubbed,
};
use hippocampus::domain::{
    Change, ChangeRecord, Hlc, LangTag, OriginalEntity, OriginalField, ThreadStatus,
};
use hippocampus::schemas::{
    ForgetRequest, ForgetResponse, MergePair, MergeRequest, MergeResponse, RememberInput,
    RememberOutcome,
};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::{
    DateSort, DocListFilter, HistoryKey, LoggedChange, NewOriginal, NodeListFilter, NodeSort,
    PageAt, PageKey,
};
use serde_json::json;
use uuid::Uuid;

const CANARY: &str = "zq-canary-7f3a";

struct Fx {
    store: Arc<dyn StorageAll>,
    svc: MemoryService,
    doc_handle: String,
    ced: String,
    pair: MergePair,
}

async fn open(store: &Arc<dyn StorageAll>) -> MemoryService {
    let storage: Arc<dyn hippocampus::storage::Storage> = store.clone();
    MemoryService::open(storage, Arc::new(SemanticService::off()))
        .await
        .unwrap()
}

async fn remember(svc: &MemoryService, input: serde_json::Value) -> RememberOutcome {
    let input: RememberInput = serde_json::from_value(input).unwrap();
    svc.remember(input, "test").await.unwrap()
}

async fn node_id(store: &Arc<dyn StorageAll>, name: &str) -> Uuid {
    let page = store
        .list_nodes(
            &NodeListFilter::default(),
            NodeSort::Name,
            &PageAt::First,
            100,
        )
        .await
        .unwrap();
    page.rows
        .iter()
        .find(|r| r.node.name == name)
        .unwrap()
        .node
        .id
}

async fn merge_pair(svc: &MemoryService, a: &str, b: &str) -> MergePair {
    let req = |confirm| MergeRequest {
        v: 1,
        a: a.into(),
        b: b.into(),
        confirm,
    };
    let MergeResponse::Preview(p) = svc.merge(req(None)).await.unwrap() else {
        panic!("expected preview");
    };
    svc.merge(req(Some(p.pair))).await.unwrap();
    p.pair
}

async fn forget(svc: &MemoryService, handle: &str) {
    let req = |confirm| ForgetRequest {
        v: 1,
        handle: handle.into(),
        with_documents: false,
        confirm,
    };
    let ForgetResponse::Preview(p) = svc.forget(req(None)).await.unwrap() else {
        panic!("expected preview");
    };
    svc.forget(req(Some(p.target_id))).await.unwrap();
}

async fn fx(store: Arc<dyn StorageAll>) -> Fx {
    let svc = open(&store).await;
    let out = remember(
        &svc,
        json!({
            "text": format!("Invented note about Alder and Bea {CANARY}."),
            "entities": [
                {"type": "Theme", "name": "Alder"},
                {"type": "Theme", "name": "Alder Grove"},
                {"type": "Person", "name": "Bea"},
                {"type": "Person", "name": "Ced"}
            ],
            "links": [
                {"from": "Alder Grove", "type": "related_to", "to": "Bea", "note": "first note"},
                {"from": "Bea", "type": "related_to", "to": "Alder"},
                {"from": "Bea", "type": "related_to", "to": "Ced"}
            ]
        }),
    )
    .await;
    let doc_handle = out.document.unwrap().handle;
    let ced = out.nodes[3].handle.clone();
    let pair = merge_pair(&svc, &out.nodes[0].handle, &out.nodes[1].handle).await;
    Fx {
        store,
        svc,
        doc_handle,
        ced,
        pair,
    }
}

async fn full(store: &Arc<dyn StorageAll>, node: Uuid) -> Vec<LoggedChange> {
    store
        .node_history(node, None, 10_000)
        .await
        .unwrap()
        .changes
}

fn touches(c: &LoggedChange, id: Uuid) -> bool {
    matches!(&c.record.change, Change::EdgeCreate(_, e) if e.src_id == id || e.dst_id == id)
}

fn key(c: &LoggedChange) -> HistoryKey {
    HistoryKey {
        hlc: c.record.hlc,
        seq: c.seq,
    }
}

async fn spans_merged_ids_and_edges(store: Arc<dyn StorageAll>) {
    let f = fx(store).await;
    let (s, l) = (f.pair.survivor, f.pair.loser);
    let (bea, ced) = (
        node_id(&f.store, "Bea").await,
        node_id(&f.store, "Ced").await,
    );
    let h = f.store.node_history(s, None, 1000).await.unwrap();
    assert_eq!(h.group.len(), 2);
    assert!(h.group.contains(&s) && h.group.contains(&l));
    let has = |p: &dyn Fn(&Change) -> bool| h.changes.iter().any(|c| p(&c.record.change));
    assert!(has(&|c| matches!(c, Change::NodeCreate(id, _) if *id == l)));
    assert!(has(&|c| matches!(c, Change::NodeMerge(id, _) if *id == l)));
    assert!(h.changes.iter().any(|c| touches(c, l)));
    assert!(h.changes.iter().any(|c| touches(c, s)));
    assert!(!h.changes.iter().any(|c| touches(c, ced)));
    assert!(h.changes.iter().any(|c| touches(c, bea)));
}

async fn post_merge_note_update(store: Arc<dyn StorageAll>) {
    let f = fx(store).await;
    let name = f
        .store
        .list_nodes(
            &NodeListFilter::default(),
            NodeSort::Name,
            &PageAt::First,
            100,
        )
        .await
        .unwrap()
        .rows
        .into_iter()
        .find(|r| r.node.id == f.pair.survivor)
        .unwrap()
        .node
        .name;
    remember(
        &f.svc,
        json!({
            "text": "Invented follow-up note.",
            "entities": [{"type": "Theme", "name": name}, {"type": "Person", "name": "Bea"}],
            "links": [{"from": name, "type": "related_to", "to": "Bea", "note": "second note"}]
        }),
    )
    .await;
    let rows = full(&f.store, f.pair.survivor).await;
    assert!(rows.iter().any(|c| matches!(
        &c.record.change,
        Change::EdgeUpdate(_, e) if e.set.note.as_deref() == Some("second note")
    )));
}

async fn keyset_walk_matches_full_scan(store: Arc<dyn StorageAll>) {
    let f = fx(store).await;
    let s = f.pair.survivor;
    let mut tx = f.store.begin_write().await.unwrap();
    let late = ChangeRecord {
        change_id: Uuid::from_u128(900),
        device_id: "late".into(),
        hlc: Hlc { ms: 1, counter: 0 },
        change: Change::NodeAddAlias(
            s,
            NodeAddAlias {
                v: PAYLOAD_V,
                alias: "Old Alder".into(),
            },
        ),
    };
    assert!(tx.append_applied(&late, false).await.unwrap());
    tx.commit().await.unwrap();
    let all = full(&f.store, s).await;
    let mut sorted = all
        .iter()
        .map(|c| (c.record.hlc.encode(), c.seq))
        .collect::<Vec<_>>();
    sorted.sort();
    sorted.reverse();
    let got = all
        .iter()
        .map(|c| (c.record.hlc.encode(), c.seq))
        .collect::<Vec<_>>();
    assert_eq!(got, sorted);
    assert_eq!(all.last().unwrap().record.change_id, Uuid::from_u128(900));
    for limit in [1u32, 2, 7] {
        let (mut seen, mut before) = (Vec::new(), None::<HistoryKey>);
        loop {
            let page = f
                .store
                .node_history(s, before.as_ref(), limit)
                .await
                .unwrap();
            seen.extend(page.changes.iter().map(|c| c.seq));
            if page.changes.len() < limit as usize {
                break;
            }
            before = page.changes.last().map(key);
        }
        assert_eq!(
            seen,
            all.iter().map(|c| c.seq).collect::<Vec<_>>(),
            "limit {limit}"
        );
    }
}

async fn excludes_scrubbed(store: Arc<dyn StorageAll>) {
    let f = fx(store).await;
    let (bea, ced) = (
        node_id(&f.store, "Bea").await,
        node_id(&f.store, "Ced").await,
    );
    let docs = f.store.node_history(bea, None, 1000).await.unwrap();
    assert!(docs.changes.iter().any(|c| touches(c, ced)));
    forget(&f.svc, &f.ced).await;
    let mut tx = f.store.begin_write().await.unwrap();
    let scrubbed = ChangeRecord {
        change_id: Uuid::from_u128(901),
        device_id: "test".into(),
        hlc: Hlc { ms: 2, counter: 0 },
        change: Change::Scrubbed(
            f.pair.survivor,
            Scrubbed {
                entity: "node",
                op: "update",
            },
        ),
    };
    assert!(tx.append_applied(&scrubbed, false).await.unwrap());
    tx.commit().await.unwrap();
    let after = full(&f.store, bea).await;
    assert!(!after.iter().any(|c| touches(c, ced)));
    assert!(
        !after
            .iter()
            .any(|c| matches!(c.record.change, Change::Scrubbed(..) | Change::Redact(..)))
    );
    let adds = |rows: &[LoggedChange]| {
        rows.iter()
            .filter(|c| matches!(c.record.change, Change::NodeDocumentAdd(..)))
            .count()
    };
    let s = f.pair.survivor;
    let before = adds(&full(&f.store, s).await);
    assert!(before > 0);
    forget(&f.svc, &f.doc_handle).await;
    let rows = full(&f.store, s).await;
    assert_eq!(adds(&rows), before);
    assert!(
        !rows
            .iter()
            .any(|c| matches!(c.record.change, Change::Scrubbed(..)))
    );
}

async fn statements_cover_the_merged_group(store: Arc<dyn StorageAll>) {
    let f = fx(store).await;
    let (s, l) = (f.pair.survivor, f.pair.loser);
    let ced = node_id(&f.store, "Ced").await;
    let status = |status| NodeSet {
        v: STATUS_V,
        set: NodeFields {
            status: Some(status),
            ..NodeFields::default()
        },
    };
    let text = |name: Option<&str>, summary: Option<&str>| NodeSet {
        v: PAYLOAD_V,
        set: NodeFields {
            name: name.map(str::to_owned),
            summary: summary.map(str::to_owned),
            status: None,
        },
    };
    let changes = [
        Change::NodeUpdate(s, status(ThreadStatus::Open)),
        Change::NodeUpdate(l, status(ThreadStatus::Closed)),
        Change::NodeUpdate(ced, status(ThreadStatus::Closed)),
        Change::NodeUpdate(s, text(Some("Invented rename"), None)),
        Change::NodeUpdate(s, text(None, Some("Invented summary"))),
        Change::Scrubbed(
            s,
            Scrubbed {
                entity: "node",
                op: "update",
            },
        ),
    ];
    let mut tx = f.store.begin_write().await.unwrap();
    for (i, change) in changes.into_iter().enumerate() {
        let record = ChangeRecord {
            change_id: Uuid::from_u128(700 + i as u128),
            device_id: "test".into(),
            hlc: Hlc {
                ms: 10 + i as u64,
                counter: 0,
            },
            change,
        };
        assert!(tx.append_applied(&record, false).await.unwrap());
    }
    tx.commit().await.unwrap();
    let mut found: Vec<Uuid> = f
        .store
        .thread_statements(s)
        .await
        .unwrap()
        .iter()
        .map(|c| c.record.change_id)
        .collect();
    found.sort_unstable();
    assert_eq!(found, [Uuid::from_u128(700), Uuid::from_u128(701)]);
}
both_engines!(
    statements_cover_the_merged_group,
    statements_cover_the_merged_group_sqlite,
    statements_cover_the_merged_group_pg
);

async fn linked_docs_filter(store: Arc<dyn StorageAll>) {
    let f = fx(store).await;
    for i in 0..3 {
        remember(
            &f.svc,
            json!({
                "text": format!("Invented extra note {i} about Alder."),
                "entities": [{"type": "Theme", "name": "Alder"}]
            }),
        )
        .await;
    }
    remember(
        &f.svc,
        json!({"text": "Invented unrelated note.", "entities": [{"type": "Person", "name": "Dov"}]}),
    )
    .await;
    let alder = node_id(&f.store, "Alder").await;
    let filter = DocListFilter {
        node: Some(alder),
        ..Default::default()
    };
    let all = f
        .store
        .list_documents(
            &DocListFilter::default(),
            DateSort::Newest,
            &PageAt::First,
            100,
        )
        .await
        .unwrap();
    let linked = f
        .store
        .list_documents(&filter, DateSort::Newest, &PageAt::First, 100)
        .await
        .unwrap();
    assert_eq!(all.total, 5);
    assert_eq!(linked.total, 4);
    assert_eq!(linked.rows.len(), 4);
    let (mut seen, mut at) = (Vec::new(), PageAt::First);
    loop {
        let page = f
            .store
            .list_documents(&filter, DateSort::Newest, &at, 1)
            .await
            .unwrap();
        let Some(r) = page.rows.first() else { break };
        seen.push(r.doc.id);
        at = PageAt::After(PageKey {
            ms: r.created_at,
            id: r.doc.id,
            text: Some(r.doc.date_label.clone()),
        });
    }
    assert_eq!(
        seen,
        linked.rows.iter().map(|r| r.doc.id).collect::<Vec<_>>()
    );
}

async fn document_original_roundtrip(store: Arc<dyn StorageAll>) {
    let f = fx(store).await;
    let docs = f
        .store
        .list_documents(
            &DocListFilter::default(),
            DateSort::Newest,
            &PageAt::First,
            10,
        )
        .await
        .unwrap();
    let id = docs.rows[0].doc.id;
    assert_eq!(f.store.document_original(id).await.unwrap(), None);
    let mut tx = f.store.begin_write().await.unwrap();
    tx.insert_original(&NewOriginal {
        entity_id: id,
        entity: OriginalEntity::Document,
        field: OriginalField::Text,
        lang: LangTag::new("es").unwrap(),
        text: format!("Nota inventada {CANARY}"),
        at_ms: 1,
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let got = f.store.document_original(id).await.unwrap().unwrap();
    assert_eq!(got.lang, LangTag::new("es").unwrap());
    assert!(got.text.contains(CANARY));
    forget(&f.svc, &f.doc_handle).await;
    assert_eq!(f.store.document_original(id).await.unwrap(), None);
}

both_engines!(
    spans_merged_ids_and_edges,
    history_spans_merged_ids_and_edges_sqlite,
    history_spans_merged_ids_and_edges_pg
);
both_engines!(
    post_merge_note_update,
    history_post_merge_note_update_sqlite,
    history_post_merge_note_update_pg
);
both_engines!(
    keyset_walk_matches_full_scan,
    history_keyset_walk_matches_full_scan_sqlite,
    history_keyset_walk_matches_full_scan_pg
);
both_engines!(
    excludes_scrubbed,
    history_excludes_scrubbed_sqlite,
    history_excludes_scrubbed_pg
);
both_engines!(
    linked_docs_filter,
    linked_docs_filter_sqlite,
    linked_docs_filter_pg
);
both_engines!(
    document_original_roundtrip,
    document_original_roundtrip_sqlite,
    document_original_roundtrip_pg
);
