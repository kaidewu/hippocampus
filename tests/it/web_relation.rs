use crate::common;

use std::sync::Arc;

use common::web::{get, login};
use common::{TestCloud, both_clouds};
use hippocampus::domain::handle_key;
use hippocampus::schemas::{
    ForgetRequest, ForgetResponse, MergePair, MergeRequest, MergeResponse, RememberInput,
    RememberOutcome,
};
use hippocampus::services::{MemoryService, SemanticService};
use serde_json::{Value, json};

async fn memory(cloud: &TestCloud) -> MemoryService {
    MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap()
}

async fn remember_as(memory: &MemoryService, value: Value, client: &str) -> RememberOutcome {
    let input: RememberInput = serde_json::from_value(value).unwrap();
    memory.remember(input, client).await.unwrap()
}

async fn remember(memory: &MemoryService, value: Value) -> RememberOutcome {
    remember_as(memory, value, "invented-cli").await
}

async fn merge_pair(memory: &MemoryService, a: &str, b: &str) -> MergePair {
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
    p.pair
}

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

fn key(handle: &str) -> &str {
    handle.split_once(':').unwrap().1
}

fn people(names: &[&str]) -> Value {
    names
        .iter()
        .map(|n| json!({"type": "Person", "name": n}))
        .collect()
}

fn url(from: &str, edge_type: &str, to: &str) -> String {
    format!(
        "/api/relation?from={}&type={edge_type}&to={}",
        key(from),
        key(to)
    )
}

async fn status_of(cloud: &TestCloud, cookie: &str, path: &str) -> (u16, String) {
    let reply = get(cloud.addr, path, Some(cookie)).await;
    assert_eq!(reply.header("cache-control"), Some("no-store"), "{path}");
    (reply.status, reply.text())
}

async fn found(cloud: &TestCloud, cookie: &str, path: &str) -> Value {
    let (status, body) = status_of(cloud, cookie, path).await;
    assert_eq!(status, 200, "{path}: {body}");
    serde_json::from_str(&body).unwrap()
}

async fn recorded_source(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let text = format!("Invented note about Alder and Bea. {}", "é".repeat(700));
    let out = remember_as(
        &memory,
        json!({
            "text": text,
            "occurred_at": "2026-03",
            "entities": people(&["Alder", "Bea"]),
            "links": [{"from": "Alder", "type": "friend_of", "to": "Bea", "note": "met once"}]
        }),
        "Marta Vega",
    )
    .await;
    let (alder, bea, doc) = (
        &out.nodes[0].handle,
        &out.nodes[1].handle,
        out.document.unwrap().handle,
    );
    let cookie = login(&cloud).await;
    let got = found(&cloud, &cookie, &url(alder, "friend_of", bea)).await;
    assert_eq!(got["from"]["handle"], alder.as_str());
    assert_eq!(got["from"]["name"], "Alder");
    assert_eq!(got["to"]["handle"], bea.as_str());
    assert_eq!(got["to"]["node_type"], "Person");
    assert_eq!(got["edge_type"], "friend_of");
    assert_eq!(got["note"], "met once");
    let source = &got["source"];
    assert_eq!(source["state"], "recorded");
    assert_eq!(source["handle"], doc.as_str());
    assert_eq!(source["author"], "agent");
    assert_eq!(source["client"], "Marta Vega");
    assert_eq!(source["kind"], "reflection");
    assert_eq!(source["occurred_at"], "2026-03");
    assert_eq!(source["saved_at"], got["recorded_at"]);
    assert_eq!(source["truncated"], true);
    let start: String = text.chars().take(600).collect();
    assert_eq!(source["excerpt"], start.as_str());

    for path in [
        url(bea, "friend_of", alder),
        url(alder, "related_to", bea),
        url("n:zzzzzz", "friend_of", bea),
    ] {
        assert_eq!(status_of(&cloud, &cookie, &path).await.0, 404, "{path}");
    }
    let good = url(alder, "friend_of", bea);
    for path in [
        url("n:zzzzzz", "Bad", bea),
        url("n:AB!", "friend_of", bea),
        format!("{good}&extra=1"),
        "/api/relation?from=abcdef&type=friend_of".to_owned(),
    ] {
        assert_eq!(status_of(&cloud, &cookie, &path).await.0, 400, "{path}");
    }
    let reply = get(cloud.addr, &good, None).await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    assert!(!reply.text().contains("Alder"));

    forget(&memory, bea).await;
    assert_eq!(status_of(&cloud, &cookie, &good).await.0, 410);
}
both_clouds!(recorded_source, recorded_source_sqlite, recorded_source_pg);

async fn each_relationship_has_its_own(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let mut handles = Vec::new();
    let mut docs = Vec::new();
    for (i, (from, edge_type, to)) in [
        ("Alder", "friend_of", "Bea"),
        ("Alder", "knows", "Bea"),
        ("Bea", "friend_of", "Alder"),
    ]
    .into_iter()
    .enumerate()
    {
        let out = remember(
            &memory,
            json!({
                "text": format!("Invented evening number {i}."),
                "entities": people(&["Alder", "Bea"]),
                "links": [{"from": from, "type": edge_type, "to": to, "note": format!("note {i}")}]
            }),
        )
        .await;
        docs.push(out.document.unwrap().handle);
        if handles.is_empty() {
            handles = out.nodes.into_iter().map(|n| n.handle).collect();
        }
    }
    remember(
        &memory,
        json!({
            "text": "Invented later evening.",
            "entities": people(&["Alder", "Bea"]),
            "links": [{"from": "Alder", "type": "friend_of", "to": "Bea", "note": "newer"}]
        }),
    )
    .await;
    let (alder, bea) = (&handles[0], &handles[1]);
    let cookie = login(&cloud).await;
    for (path, note, doc) in [
        (url(alder, "friend_of", bea), "newer", &docs[0]),
        (url(alder, "knows", bea), "note 1", &docs[1]),
        (url(bea, "friend_of", alder), "note 2", &docs[2]),
    ] {
        let got = found(&cloud, &cookie, &path).await;
        assert_eq!(got["note"], note, "{path}");
        assert_eq!(got["source"]["handle"], doc.as_str(), "{path}");
        assert_eq!(got["source"]["truncated"], false);
        assert_eq!(got["source"]["occurred_at"], Value::Null);
    }
}
both_clouds!(
    each_relationship_has_its_own,
    each_relationship_has_its_own_sqlite,
    each_relationship_has_its_own_pg
);

async fn none_and_forgotten(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let out = remember(
        &memory,
        json!({
            "entities": people(&["Alder", "Bea", "Ced"]),
            "links": [{"from": "Alder", "type": "friend_of", "to": "Bea"}]
        }),
    )
    .await;
    let (alder, bea) = (&out.nodes[0].handle, &out.nodes[1].handle);
    let ced = &out.nodes[2].handle;
    let mention = remember(
        &memory,
        json!({"text": "Invented mention of both.", "entities": people(&["Alder", "Bea"])}),
    )
    .await
    .document
    .unwrap()
    .handle;
    let source = remember(
        &memory,
        json!({
            "text": "Invented zq-canary-7f3a afternoon.",
            "occurred_at": "2019-07-23",
            "entities": people(&["Alder", "Ced"]),
            "links": [{"from": "Alder", "type": "friend_of", "to": "Ced"}]
        }),
    )
    .await
    .document
    .unwrap()
    .handle;
    let cookie = login(&cloud).await;

    let (status, body) = status_of(&cloud, &cookie, &url(alder, "friend_of", bea)).await;
    assert_eq!(status, 200);
    let got: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(got["source"], json!({"state": "none"}));
    assert!(!body.contains(key(&mention)), "{body}");

    forget(&memory, &source).await;
    let (status, body) = status_of(&cloud, &cookie, &url(alder, "friend_of", ced)).await;
    assert_eq!(status, 200);
    let got: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(got["source"], json!({"state": "forgotten"}));
    for gone in ["zq-canary", key(&source), "2019-07-23"] {
        assert!(!body.contains(gone), "{gone}: {body}");
    }
}
both_clouds!(
    none_and_forgotten,
    none_and_forgotten_sqlite,
    none_and_forgotten_pg
);

async fn merged_pages(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let first = remember(
        &memory,
        json!({
            "entities": people(&["Alder", "Ced"]),
            "links": [{"from": "Alder", "type": "friend_of", "to": "Ced"}]
        }),
    )
    .await;
    let second = remember(
        &memory,
        json!({
            "text": "Invented note under the second name.",
            "entities": people(&["Alder Grove", "Ced", "Bea"]),
            "links": [
                {"from": "Alder Grove", "type": "friend_of", "to": "Ced"},
                {"from": "Alder Grove", "type": "knows", "to": "Bea"}
            ]
        }),
    )
    .await;
    let (grove, ced, bea) = (
        &second.nodes[0].handle,
        &second.nodes[1].handle,
        &second.nodes[2].handle,
    );
    let pair = merge_pair(&memory, &first.nodes[0].handle, grove).await;
    let loser = format!("n:{}", handle_key(&pair.loser));
    let survivor = format!("n:{}", handle_key(&pair.survivor));
    assert_eq!(&loser[..grove.len()], grove.as_str());
    let cookie = login(&cloud).await;

    let got = found(&cloud, &cookie, &url(&loser, "knows", bea)).await;
    assert_eq!(got["from"]["name"], "Alder");
    assert_eq!(got["source"]["state"], "recorded");
    let got = found(&cloud, &cookie, &url(&survivor, "friend_of", ced)).await;
    assert_eq!(got["source"], json!({"state": "none"}));

    forget(&memory, &second.document.unwrap().handle).await;
    let got = found(&cloud, &cookie, &url(&survivor, "knows", bea)).await;
    assert_eq!(got["source"], json!({"state": "forgotten"}));
    let got = found(&cloud, &cookie, &url(&survivor, "friend_of", ced)).await;
    assert_eq!(got["source"], json!({"state": "none"}));
}
both_clouds!(merged_pages, merged_pages_sqlite, merged_pages_pg);
