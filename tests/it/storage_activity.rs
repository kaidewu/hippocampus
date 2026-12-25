use crate::common;

use std::sync::Arc;

use common::engines::{StorageAll, both_engines};
use hippocampus::domain::change::{NodeAddAlias, NodeCreate, PAYLOAD_V};
use hippocampus::domain::{Change, ChangeRecord, Hlc, NodeType};
use hippocampus::schemas::{ForgetRequest, ForgetResponse, RememberInput};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::{ActivityFilter, Contact, HistoryKey, LoggedChange, NewToken, Storage};
use serde_json::json;
use uuid::Uuid;

fn hlc(ms: u64, counter: u16) -> Hlc {
    Hlc { ms, counter }
}

fn open_filter() -> ActivityFilter {
    ActivityFilter {
        from: Hlc::ZERO,
        below: HistoryKey {
            hlc: hlc(9_999_999_999_999, u16::MAX),
            seq: i64::MAX,
        },
        entity: None,
        op: None,
        device: None,
        client: None,
    }
}

fn create(device: &str, at: Hlc, id: u128) -> ChangeRecord {
    ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: device.into(),
        hlc: at,
        change: Change::NodeCreate(
            Uuid::from_u128(id),
            NodeCreate {
                v: PAYLOAD_V,
                node_type: NodeType::Theme,
                name: format!("Alder {id}"),
                summary: None,
                created_at: 1,
            },
        ),
    }
}

fn alias(device: &str, at: Hlc, id: u128) -> ChangeRecord {
    ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: device.into(),
        hlc: at,
        change: Change::NodeAddAlias(
            Uuid::from_u128(id),
            NodeAddAlias {
                v: PAYLOAD_V,
                alias: "Harbor".into(),
            },
        ),
    }
}

async fn seed(store: &Arc<dyn StorageAll>) {
    let rows = [
        create("laptop", hlc(10, 0), 1),
        create("laptop", hlc(10, 0), 2),
        alias("desk", hlc(10, 0), 1),
        create("desk", hlc(20, 0), 3),
        alias("laptop", hlc(20, 1), 3),
        create("laptop", hlc(5, 0), 4),
    ];
    let mut tx = store.begin_write().await.unwrap();
    for row in &rows {
        tx.append_change(row).await.unwrap();
    }
    tx.commit().await.unwrap();
}

fn key(row: &LoggedChange) -> (Hlc, i64) {
    (row.record.hlc, row.seq)
}

async fn paging(store: Arc<dyn StorageAll>) {
    seed(&store).await;
    let all = store.activity(&open_filter(), 100).await.unwrap();
    assert_eq!(all.len(), 6);
    assert!(all.windows(2).all(|w| key(&w[0]) > key(&w[1])));
    let mut seen = Vec::new();
    let mut filter = open_filter();
    for _ in 0..10 {
        let page = store.activity(&filter, 2).await.unwrap();
        let Some(last) = page.last() else { break };
        filter.below = HistoryKey {
            hlc: last.record.hlc,
            seq: last.seq,
        };
        seen.extend(page);
    }
    assert_eq!(seen, all);
}

both_engines!(
    paging,
    activity_pages_without_gap_or_dup,
    activity_pages_without_gap_or_dup_pg
);

async fn filters(store: Arc<dyn StorageAll>) {
    seed(&store).await;
    let count = |f: ActivityFilter| {
        let store = store.clone();
        async move { store.activity(&f, 100).await.unwrap().len() }
    };
    let base = open_filter;
    assert_eq!(
        count(ActivityFilter {
            entity: Some("node".into()),
            ..base()
        })
        .await,
        6
    );
    assert_eq!(
        count(ActivityFilter {
            entity: Some("edge".into()),
            ..base()
        })
        .await,
        0
    );
    assert_eq!(
        count(ActivityFilter {
            op: Some("add_alias".into()),
            ..base()
        })
        .await,
        2
    );
    assert_eq!(
        count(ActivityFilter {
            device: Some("desk".into()),
            ..base()
        })
        .await,
        2
    );
    let combined = ActivityFilter {
        op: Some("create".into()),
        device: Some("laptop".into()),
        ..base()
    };
    assert_eq!(count(combined).await, 3);
    assert_eq!(
        count(ActivityFilter {
            from: hlc(10, 0),
            ..base()
        })
        .await,
        5
    );
    let below = HistoryKey {
        hlc: hlc(20, 0),
        seq: 0,
    };
    assert_eq!(count(ActivityFilter { below, ..base() }).await, 4);
}

both_engines!(
    filters,
    activity_filters_each_and_combined,
    activity_filters_each_and_combined_pg
);

const CANARY: &str = "zq-canary-7d41";

async fn remembered(store: &Arc<dyn StorageAll>) -> (MemoryService, Vec<String>) {
    let storage: Arc<dyn Storage> = store.clone();
    let svc = MemoryService::open(storage, Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": format!("Invented note about Alder and Harbor {CANARY}."),
        "entities": [
            {"type": "Theme", "name": "Alder"},
            {"type": "Place", "name": "Harbor"}
        ],
        "links": [{"from": "Alder", "type": "related_to", "to": "Harbor"}]
    }))
    .unwrap();
    let out = svc.remember(input, "claude-test").await.unwrap();
    let handles = out.nodes.iter().map(|n| n.handle.clone()).collect();
    (svc, handles)
}

async fn forget_with_documents(svc: &MemoryService, handle: &str) {
    let req = |confirm| ForgetRequest {
        v: 1,
        handle: handle.into(),
        with_documents: true,
        confirm,
    };
    let ForgetResponse::Preview(p) = svc.forget(req(None)).await.unwrap() else {
        panic!("expected preview");
    };
    svc.forget(req(Some(p.target_id))).await.unwrap();
}

async fn clients(store: Arc<dyn StorageAll>) {
    let (svc, handles) = remembered(&store).await;
    let by_client = |name: &str| ActivityFilter {
        client: Some(name.into()),
        ..open_filter()
    };
    let rows = store
        .activity(&by_client("claude-test"), 100)
        .await
        .unwrap();
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| {
        matches!(
            r.record.change.entity(),
            "document" | "persona" | "conversation"
        )
    }));
    assert!(
        store
            .activity(&by_client("other"), 100)
            .await
            .unwrap()
            .is_empty()
    );
    forget_with_documents(&svc, &handles[0]).await;
    let after = store
        .activity(&by_client("claude-test"), 100)
        .await
        .unwrap();
    assert!(after.len() < rows.len());
}

both_engines!(
    clients,
    activity_client_only_stamped_rows,
    activity_client_only_stamped_rows_pg
);

async fn forgotten(store: Arc<dyn StorageAll>) {
    let (svc, handles) = remembered(&store).await;
    forget_with_documents(&svc, &handles[0]).await;
    let rows = store.activity(&open_filter(), 100).await.unwrap();
    assert!(
        rows.iter()
            .any(|r| matches!(r.record.change, Change::Redact(..)))
    );
    assert!(
        rows.iter()
            .any(|r| matches!(r.record.change, Change::Scrubbed(..)))
    );
    assert!(!format!("{rows:?}").contains(CANARY));
}

both_engines!(
    forgotten,
    activity_keeps_scrubbed_and_redact_rows,
    activity_keeps_scrubbed_and_redact_rows_pg
);

fn token(name: &str, seed: u8, created_at: i64) -> NewToken {
    NewToken {
        token_id: Uuid::now_v7(),
        digest: [seed; 32],
        name: name.into(),
        created_at,
    }
}

fn contact(at: i64, pull_cursor: Option<i64>, device_id: Option<&str>) -> Contact {
    Contact {
        at,
        pull_cursor,
        device_id: device_id.map(str::to_owned),
    }
}

async fn facets(store: Arc<dyn StorageAll>) {
    seed(&store).await;
    remembered(&store).await;
    let (old, new) = (token("desk-old", 1, 10), token("desk-new", 2, 20));
    store.insert_token(&old).await.unwrap();
    store.insert_token(&new).await.unwrap();
    for t in [&old, &new] {
        store
            .record_contact(t.token_id, &contact(5, None, Some("desk")))
            .await
            .unwrap();
    }
    store.revoke_token(old.token_id, 30).await.unwrap();
    let newer_revoked = token("desk-revoked", 3, 40);
    store.insert_token(&newer_revoked).await.unwrap();
    store
        .record_contact(newer_revoked.token_id, &contact(5, None, Some("desk")))
        .await
        .unwrap();
    store
        .revoke_token(newer_revoked.token_id, 50)
        .await
        .unwrap();
    let rows = store.activity_facets().await.unwrap();
    let ids: Vec<&str> = rows.devices.iter().map(|d| d.0.as_str()).collect();
    assert!(ids.contains(&"laptop") && ids.contains(&"desk") && ids.contains(&"cloud"));
    let named = |id: &str| rows.devices.iter().find(|d| d.0 == id).unwrap().1.clone();
    assert_eq!(named("desk").as_deref(), Some("desk-new"));
    assert_eq!(named("laptop"), None);
    assert_eq!(rows.clients, vec!["claude-test".to_owned()]);
}

both_engines!(
    facets,
    facets_devices_names_clients,
    facets_devices_names_clients_pg
);

async fn coalesce(store: Arc<dyn StorageAll>) {
    let t = token("laptop", 7, 1);
    store.insert_token(&t).await.unwrap();
    let listed = || async { store.list_tokens().await.unwrap().remove(0) };
    let fresh = listed().await;
    assert_eq!(
        (fresh.last_seen_at, fresh.pull_cursor, fresh.device_id),
        (None, None, None)
    );
    store
        .record_contact(t.token_id, &contact(100, None, Some("laptop")))
        .await
        .unwrap();
    store
        .record_contact(t.token_id, &contact(200, Some(41), None))
        .await
        .unwrap();
    let row = listed().await;
    assert_eq!(row.last_seen_at, Some(200));
    assert_eq!(row.pull_cursor, Some(41));
    assert_eq!(row.device_id.as_deref(), Some("laptop"));
    store
        .record_contact(t.token_id, &contact(300, None, None))
        .await
        .unwrap();
    let row = listed().await;
    assert_eq!(row.last_seen_at, Some(300));
    assert_eq!(row.pull_cursor, Some(41));
    assert_eq!(row.device_id.as_deref(), Some("laptop"));
}

both_engines!(
    coalesce,
    record_contact_coalesces,
    record_contact_coalesces_pg
);

async fn active(store: Arc<dyn StorageAll>) {
    let (live, dead) = (token("laptop", 8, 1), token("desk", 9, 2));
    store.insert_token(&live).await.unwrap();
    store.insert_token(&dead).await.unwrap();
    store.revoke_token(dead.token_id, 5).await.unwrap();
    assert_eq!(
        store.active_token(&live.digest).await.unwrap(),
        Some(live.token_id)
    );
    assert_eq!(store.active_token(&dead.digest).await.unwrap(), None);
    assert_eq!(store.active_token(&[0; 32]).await.unwrap(), None);
}

both_engines!(active, active_token_id_or_none, active_token_id_or_none_pg);
