use crate::common;

use std::sync::Arc;

use common::web::{get, login};
use common::{TestCloud, both_clouds};
use hippocampus::domain::handle_key;
use hippocampus::schemas::{
    ForgetRequest, ForgetResponse, MergeRequest, MergeResponse, RememberInput,
};
use hippocampus::services::{MemoryService, SemanticService};
use serde_json::{Value, json};

const CANARY: &str = "zq-canary-7f3a";

async fn memory(cloud: &TestCloud) -> MemoryService {
    MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap()
}

async fn remember(memory: &MemoryService, value: Value) -> Vec<String> {
    let input: RememberInput = serde_json::from_value(value).unwrap();
    let out = memory.remember(input, "invented-cli").await.unwrap();
    out.nodes.into_iter().map(|n| n.handle).collect()
}

async fn graph(cloud: &TestCloud, cookie: &str) -> Value {
    let reply = get(cloud.addr, "/api/graph", Some(cookie)).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    serde_json::from_slice(&reply.body).unwrap()
}

fn degree(body: &Value, name: &str) -> Option<u64> {
    let node = body["nodes"]
        .as_array()?
        .iter()
        .find(|n| n["name"] == name)?;
    node["degree"].as_u64()
}

/// `(stored source name, type)` for each relation of the pair, sorted by type.
fn relations_between(body: &Value, a: &str, b: &str) -> Vec<(String, String)> {
    let name_of = |handle: &Value| {
        let node = body["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| &n["handle"] == handle)
            .unwrap();
        node["name"].as_str().unwrap().to_owned()
    };
    let link = body["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| {
            let ends = [name_of(&l["source"]), name_of(&l["target"])];
            ends.iter().any(|n| n == a) && ends.iter().any(|n| n == b)
        })
        .unwrap();
    link["relations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let from = if r["dir"] == "out" {
                &link["source"]
            } else {
                &link["target"]
            };
            (name_of(from), r["edge_type"].as_str().unwrap().to_owned())
        })
        .collect()
}

async fn graph_requires_session(cloud: TestCloud) {
    let reply = get(cloud.addr, "/api/graph", None).await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.error().error, "unauthorized");
    assert!(!reply.text().contains("relations"));
}
both_clouds!(
    graph_requires_session,
    graph_requires_session_sqlite,
    graph_requires_session_pg
);

async fn graph_empty(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let body = graph(&cloud, &cookie).await;
    assert_eq!(body, json!({"nodes": [], "links": [], "total": 0}));
}
both_clouds!(graph_empty, graph_empty_sqlite, graph_empty_pg);

async fn no_store_header(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let reply = get(cloud.addr, "/api/graph", Some(&cookie)).await;
    assert_eq!(reply.header("cache-control"), Some("no-store"));
}
both_clouds!(no_store_header, no_store_header_sqlite, no_store_header_pg);

async fn graph_full(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    remember(
        &memory,
        json!({
            "text": format!("Invented note about Alder, Harbor and Fair. {CANARY}"),
            "entities": [
                {"type": "Self", "name": "Me"},
                {"type": "Theme", "name": "Alder"},
                {"type": "Place", "name": "Harbor"},
                {"type": "Event", "name": "Fair"}
            ],
            "links": [
                {"from": "Me", "type": "related_to", "to": "Alder"},
                {"from": "Alder", "type": "related_to", "to": "Harbor"},
                {"from": "Harbor", "type": "friend_of", "to": "Alder", "note": format!("{CANARY} note")},
                {"from": "Alder", "type": "related_to", "to": "Fair"}
            ]
        }),
    )
    .await;
    let cookie = login(&cloud).await;
    let body = graph(&cloud, &cookie).await;
    assert_eq!(body["total"], 4);
    assert_eq!(degree(&body, "Alder"), Some(4));
    assert_eq!(degree(&body, "Harbor"), Some(2));
    assert_eq!(degree(&body, "Fair"), Some(1));
    assert_eq!(degree(&body, "Me"), Some(1));
    let me = body["nodes"].as_array().unwrap();
    assert!(me.iter().any(|n| n["node_type"] == "Self"));
    let links = body["links"].as_array().unwrap();
    assert_eq!(links.len(), 3);
    let handles: Vec<&str> = me.iter().map(|n| n["handle"].as_str().unwrap()).collect();
    for l in links {
        assert!(handles.contains(&l["source"].as_str().unwrap()));
        assert!(handles.contains(&l["target"].as_str().unwrap()));
    }
    assert_eq!(
        relations_between(&body, "Alder", "Harbor"),
        [
            ("Harbor".to_owned(), "friend_of".to_owned()),
            ("Alder".to_owned(), "related_to".to_owned()),
        ]
    );
    let text = body.to_string();
    for absent in [CANARY, "\"note\"", "\"text\"", "\"d:"] {
        assert!(!text.contains(absent), "{absent} in {text}");
    }
    let reply = get(cloud.addr, "/api/library/nodes", Some(&cookie)).await;
    let library: Value = serde_json::from_slice(&reply.body).unwrap();
    for item in library["items"].as_array().unwrap() {
        assert!(
            handles.contains(&item["handle"].as_str().unwrap()),
            "{item}"
        );
    }
}
both_clouds!(graph_full, graph_full_sqlite, graph_full_pg);

async fn forget(memory: &MemoryService, handle: &str) {
    let req = |confirm| ForgetRequest {
        v: 1,
        handle: handle.into(),
        with_documents: false,
        confirm,
    };
    let ForgetResponse::Preview(p) = memory.forget(req(None)).await.unwrap() else {
        panic!("expected preview");
    };
    memory.forget(req(Some(p.target_id))).await.unwrap();
}

async fn merge(memory: &MemoryService, a: &str, b: &str) -> String {
    let req = |confirm| MergeRequest {
        v: 1,
        a: a.into(),
        b: b.into(),
        confirm,
    };
    let MergeResponse::Preview(p) = memory.merge(req(None)).await.unwrap() else {
        panic!("expected preview");
    };
    memory.merge(req(Some(p.pair))).await.unwrap();
    handle_key(&p.pair.loser)
}

async fn graph_excludes_forgotten_and_merged(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let h = remember(
        &memory,
        json!({
            "text": "Invented note about Alder, a twin, Harbor and a canary.",
            "entities": [
                {"type": "Theme", "name": "Alder"},
                {"type": "Theme", "name": "Alder Twin"},
                {"type": "Place", "name": "Harbor"},
                {"type": "Event", "name": format!("Fair {CANARY}")}
            ],
            "links": [
                {"from": "Alder", "type": "related_to", "to": "Harbor"},
                {"from": "Alder", "type": "related_to", "to": format!("Fair {CANARY}")},
                {"from": "Alder Twin", "type": "related_to", "to": "Harbor"}
            ]
        }),
    )
    .await;
    let cookie = login(&cloud).await;
    assert_eq!(degree(&graph(&cloud, &cookie).await, "Harbor"), Some(2));

    forget(&memory, &h[3]).await;
    let body = graph(&cloud, &cookie).await;
    assert!(!body.to_string().contains(CANARY));
    assert_eq!(degree(&body, "Alder"), Some(1));

    let loser = merge(&memory, &h[0], &h[1]).await;
    let body = graph(&cloud, &cookie).await;
    assert_eq!(body["total"], 2);
    assert_eq!(degree(&body, "Harbor"), Some(1));
    let text = body.to_string();
    assert!(!text.contains(&format!("n:{}", &loser[..6])), "{text}");
    assert_eq!(body["links"].as_array().unwrap().len(), 1);
}
both_clouds!(
    graph_excludes_forgotten_and_merged,
    graph_excludes_forgotten_and_merged_sqlite,
    graph_excludes_forgotten_and_merged_pg
);
