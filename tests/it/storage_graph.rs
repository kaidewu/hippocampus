use crate::common;

use std::collections::HashSet;
use std::sync::Arc;

use common::engines::{StorageAll, both_engines};
use hippocampus::domain::handle::render;
use hippocampus::domain::{HandleKind, NodeType, handle_key, shortest_unique_len};
use hippocampus::schemas::{
    ForgetRequest, ForgetResponse, MergePair, MergeRequest, MergeResponse, RememberInput,
};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::{GraphRows, NewEdge, NewNode, Storage};
use serde_json::json;
use uuid::Uuid;

const CANARY: &str = "zq-canary-5c2e";

struct Fx {
    pair: MergePair,
    canary: Uuid,
}

fn node_id(rows: &GraphRows, name: &str) -> Uuid {
    rows.nodes
        .iter()
        .find(|r| r.node.name == name)
        .unwrap()
        .node
        .id
}

async fn fx(store: &Arc<dyn StorageAll>) -> Fx {
    let storage: Arc<dyn Storage> = store.clone();
    let svc = MemoryService::open(storage, Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput = serde_json::from_value(json!({
        "text": "Invented note about Alder, Bea and Harbor.",
        "entities": [
            {"type": "Theme", "name": "Alder"},
            {"type": "Theme", "name": "Alder Grove"},
            {"type": "Person", "name": "Bea"},
            {"type": "Place", "name": "Harbor"},
            {"type": "Theme", "name": format!("{CANARY} topic")}
        ],
        "links": [
            {"from": "Alder Grove", "type": "related_to", "to": "Bea"},
            {"from": "Bea", "type": "related_to", "to": "Alder"},
            {"from": "Bea", "type": "friend_of", "to": "Harbor"},
            {"from": "Harbor", "type": "related_to", "to": "Alder Grove"},
            {"from": "Bea", "type": "related_to", "to": format!("{CANARY} topic")}
        ]
    }))
    .unwrap();
    let out = svc.remember(input, "test").await.unwrap();
    let req = |confirm| MergeRequest {
        v: 1,
        a: out.nodes[0].handle.clone(),
        b: out.nodes[1].handle.clone(),
        confirm,
    };
    let MergeResponse::Preview(p) = svc.merge(req(None)).await.unwrap() else {
        panic!("expected preview");
    };
    svc.merge(req(Some(p.pair))).await.unwrap();
    let canary = forget(&svc, &out.nodes[4].handle).await;
    Fx {
        pair: p.pair,
        canary,
    }
}

async fn forget(svc: &MemoryService, handle: &str) -> Uuid {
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
    p.target_id
}

async fn live_only(store: Arc<dyn StorageAll>) {
    let f = fx(&store).await;
    let (x, y) = (Uuid::from_u128(1), Uuid::from_u128(2));
    let mut tx = store.begin_write().await.unwrap();
    for (id, name) in [(x, "Fair"), (y, "Fair Copy")] {
        tx.insert_node(&NewNode {
            id,
            handle_key: handle_key(&id),
            node_type: NodeType::Theme,
            name: name.into(),
            name_norm: name.to_lowercase(),
            summary: None,
            at_ms: 1,
        })
        .await
        .unwrap();
    }
    tx.set_survivor(x, &[x, y], 1).await.unwrap();
    for (n, (src, dst)) in [(x, y), (y, f.pair.survivor), (x, x)]
        .into_iter()
        .enumerate()
    {
        tx.insert_edge(&NewEdge {
            id: Uuid::from_u128(10 + n as u128),
            src,
            dst,
            edge_type: "related_to".into(),
            note: None,
            source_doc_id: None,
            at_ms: 1,
        })
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    let rows = store.graph_rows().await.unwrap();
    let ids: HashSet<Uuid> = rows.nodes.iter().map(|r| r.node.id).collect();
    assert_eq!(ids.len(), rows.nodes.len());
    assert!(rows.nodes.iter().all(|r| !r.node.name.contains(CANARY)));
    assert!(!ids.contains(&f.canary));
    assert!(!ids.contains(&f.pair.loser) && !ids.contains(&y));
    assert!(ids.contains(&x));
    assert!(ids.contains(&f.pair.survivor));
    for name in ["Alder", "Bea", "Harbor"] {
        node_id(&rows, name);
    }
    assert!(rows.edges.iter().all(|e| e.src != e.dst));
    let harbor = node_id(&rows, "Harbor");
    let types: Vec<&str> = rows
        .edges
        .iter()
        .filter(|e| e.dst == harbor)
        .map(|e| e.edge_type.as_str())
        .collect();
    assert_eq!(types, ["friend_of"]);
    assert!(
        rows.edges
            .iter()
            .all(|e| ids.contains(&e.src) && ids.contains(&e.dst))
    );
    let survivor_edges = rows
        .edges
        .iter()
        .filter(|e| e.src == f.pair.survivor || e.dst == f.pair.survivor)
        .count();
    assert_eq!(survivor_edges, 3);
}

async fn handles_match_shortest(store: Arc<dyn StorageAll>) {
    let mut seen = std::collections::HashMap::new();
    let (a, b) = (0u128..)
        .find_map(|i| {
            let id = Uuid::from_u128(i);
            seen.insert(handle_key(&id)[..6].to_owned(), id)
                .map(|prev| (prev, id))
        })
        .unwrap();
    let mut tx = store.begin_write().await.unwrap();
    for (id, name) in [(a, "Alder"), (b, "Bea")] {
        tx.insert_node(&NewNode {
            id,
            handle_key: handle_key(&id),
            node_type: NodeType::Theme,
            name: name.into(),
            name_norm: name.to_lowercase(),
            summary: None,
            at_ms: 1,
        })
        .await
        .unwrap();
    }
    tx.set_survivor(a, &[a, b], 1).await.unwrap();
    tx.commit().await.unwrap();
    let _ = fx(&store).await;
    let rows = store.graph_rows().await.unwrap();
    assert!(rows.nodes.iter().all(|r| r.node.id != b));
    for row in &rows.nodes {
        let key = &row.node.handle_key;
        let len = shortest_unique_len(key, row.prev_handle.as_deref(), row.next_handle.as_deref());
        let want = store
            .shortest_handles(HandleKind::Node, std::slice::from_ref(key))
            .await
            .unwrap();
        assert_eq!(vec![render(HandleKind::Node, key, len)], want);
    }
    let survivor = rows.nodes.iter().find(|r| r.node.id == a).unwrap();
    let len = shortest_unique_len(
        &survivor.node.handle_key,
        survivor.prev_handle.as_deref(),
        survivor.next_handle.as_deref(),
    );
    assert!(len >= 7);
}

async fn degree_matches_node_card(store: Arc<dyn StorageAll>) {
    let _ = fx(&store).await;
    let rows = store.graph_rows().await.unwrap();
    for row in &rows.nodes {
        let id = row.node.id;
        let incident = rows
            .edges
            .iter()
            .filter(|e| e.src == id || e.dst == id)
            .count();
        let card = store.node_card(id).await.unwrap().unwrap();
        assert_eq!(incident, card.edges.len(), "{}", row.node.name);
    }
}

both_engines!(
    live_only,
    graph_rows_live_only_sqlite,
    graph_rows_live_only_pg
);
both_engines!(
    handles_match_shortest,
    graph_handles_match_shortest_sqlite,
    graph_handles_match_shortest_pg
);
both_engines!(
    degree_matches_node_card,
    graph_degree_matches_node_card_sqlite,
    graph_degree_matches_node_card_pg
);
