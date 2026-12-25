use crate::common;

use std::sync::Arc;

use common::web::{get, login, same_origin, web_request};
use common::{TestCloud, both_clouds};
use hippocampus::domain::handle_key;
use hippocampus::schemas::{
    ForgetRequest, ForgetResponse, MergeRequest, MergeResponse, RememberInput, RememberOutcome,
};
use hippocampus::services::{MemoryService, SemanticService};
use serde_json::{Value, json};

async fn memory(cloud: &TestCloud) -> MemoryService {
    MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap()
}

async fn remember(memory: &MemoryService, entities: Value) -> RememberOutcome {
    let input: RememberInput =
        serde_json::from_value(json!({"text": "An invented note.", "entities": entities})).unwrap();
    memory.remember(input, "invented-cli").await.unwrap()
}

async fn suggest(cloud: &TestCloud, cookie: &str, q: &str) -> Value {
    let reply = get(cloud.addr, &format!("/api/suggest?q={q}"), Some(cookie)).await;
    assert_eq!(reply.status, 200, "{q}: {}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    serde_json::from_slice(&reply.body).unwrap()
}

fn names(v: &Value) -> Vec<&str> {
    v["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect()
}

async fn suggest_requires_session(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let (name, _) = cookie.split_once('=').unwrap();
    let unknown = format!("{name}=unknown");
    let origin = same_origin(cloud.addr);
    let out = web_request(
        cloud.addr,
        "DELETE",
        "/api/session",
        Some(&cookie),
        Some(&origin),
        None,
        None,
    )
    .await;
    assert_eq!(out.status, 204);
    for session in [None, Some(unknown.as_str()), Some(cookie.as_str())] {
        for path in ["/api/suggest?q=vega", "/api/suggest?limit=99"] {
            let reply = get(cloud.addr, path, session).await;
            assert_eq!(reply.status, 401, "{path}");
            assert_eq!(reply.error().error, "unauthorized");
        }
    }
}
both_clouds!(
    suggest_requires_session,
    suggest_requires_session_sqlite,
    suggest_requires_session_pg
);

async fn suggest_invalid_params_400(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let cases = [
        "".to_owned(),
        "q=a&q=b".to_owned(),
        "q=".to_owned(),
        "q=%20%20".to_owned(),
        format!("q={}", "a".repeat(201)),
        "q=%00".to_owned(),
        "q=a%00".to_owned(),
        "q=%CC%81".to_owned(),
        "q=a&extra=1".to_owned(),
        "q=a&limit=99".to_owned(),
    ];
    for qs in cases {
        let reply = get(cloud.addr, &format!("/api/suggest?{qs}"), Some(&cookie)).await;
        assert_eq!(reply.status, 400, "{qs}");
        assert_eq!(reply.error().error, "invalid", "{qs}");
    }
}
both_clouds!(
    suggest_invalid_params_400,
    suggest_invalid_params_400_sqlite,
    suggest_invalid_params_400_pg
);

async fn suggest_response_and_cap(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let many: Vec<Value> = (10..22)
        .map(|n| json!({"type": "Item", "name": format!("Lantern {n}")}))
        .collect();
    remember(&memory, json!(many)).await;
    let out = remember(
        &memory,
        json!([
            {"type": "Person", "name": "Márta Vega"},
            {"type": "Place", "name": "Quiet Harbor", "aliases": ["Old Vega Dock"]}
        ]),
    )
    .await;
    let cookie = login(&cloud).await;

    let capped = suggest(&cloud, &cookie, "lantern").await;
    let expected: Vec<String> = (10..18).map(|n| format!("Lantern {n}")).collect();
    assert_eq!(names(&capped), expected);

    let found = suggest(&cloud, &cookie, "VEG%C3%81").await;
    assert_eq!(
        found,
        json!({"pages": [
            {"handle": out.nodes[0].handle, "name": "Márta Vega", "node_type": "Person", "alias": null},
            {"handle": out.nodes[1].handle, "name": "Quiet Harbor", "node_type": "Place", "alias": "Old Vega Dock"}
        ]})
    );
    let (_, key) = out.nodes[0].handle.split_once(':').unwrap();
    let page = get(cloud.addr, &format!("/api/nodes/{key}"), Some(&cookie)).await;
    assert_eq!(page.status, 200, "{}", page.text());

    assert_eq!(
        suggest(&cloud, &cookie, "nothing").await,
        json!({"pages": []})
    );
}
both_clouds!(
    suggest_response_and_cap,
    suggest_response_and_cap_sqlite,
    suggest_response_and_cap_pg
);

async fn suggest_drops_forgotten(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let out = remember(&memory, json!([{"type": "Theme", "name": "Alder"}])).await;
    let cookie = login(&cloud).await;
    assert_eq!(names(&suggest(&cloud, &cookie, "alder").await), ["Alder"]);

    let req = |confirm| ForgetRequest {
        v: 1,
        handle: out.nodes[0].handle.clone(),
        with_documents: false,
        confirm,
    };
    let ForgetResponse::Preview(p) = memory.forget(req(None)).await.unwrap() else {
        panic!("expected preview");
    };
    memory.forget(req(Some(p.target_id))).await.unwrap();
    assert!(names(&suggest(&cloud, &cookie, "alder").await).is_empty());
}
both_clouds!(
    suggest_drops_forgotten,
    suggest_drops_forgotten_sqlite,
    suggest_drops_forgotten_pg
);

async fn suggest_old_name_finds_survivor(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let out = remember(
        &memory,
        json!([{"type": "Theme", "name": "Juniper"}, {"type": "Theme", "name": "Basalt"}]),
    )
    .await;
    let req = |confirm| MergeRequest {
        v: 1,
        a: out.nodes[0].handle.clone(),
        b: out.nodes[1].handle.clone(),
        confirm,
    };
    let MergeResponse::Preview(p) = memory.merge(req(None)).await.unwrap() else {
        panic!("expected preview");
    };
    memory.merge(req(Some(p.pair))).await.unwrap();
    let loser_key = handle_key(&p.pair.loser);
    let (loser, survivor) = if loser_key.starts_with(&out.nodes[0].handle[2..]) {
        ("Juniper", "Basalt")
    } else {
        ("Basalt", "Juniper")
    };
    let cookie = login(&cloud).await;

    let found = suggest(&cloud, &cookie, loser).await;
    assert_eq!(names(&found), [survivor]);
    assert_eq!(found["pages"][0]["alias"], loser);
}
both_clouds!(
    suggest_old_name_finds_survivor,
    suggest_old_name_finds_survivor_sqlite,
    suggest_old_name_finds_survivor_pg
);
