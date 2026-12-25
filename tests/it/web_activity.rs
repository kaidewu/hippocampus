use crate::common;

use std::sync::Arc;

use common::web::{get, login};
use common::{TestCloud, both_clouds, device_token, http};
use hippocampus::domain::change::{NodeCreate, PAYLOAD_V};
use hippocampus::domain::{Change, ChangeRecord, Hlc, NodeType};
use hippocampus::schemas::{
    ActivityParams, ForgetRequest, ForgetResponse, PushRequest, RememberInput, RememberOutcome,
    WIRE_V,
};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::sync::wire;
use serde_json::{Value, json};
use uuid::Uuid;

const CANARY_FORGOTTEN: &str = "zq-canary-forgotten-1";
const CANARY_DOC: &str = "zq-canary-doc-2";
const CANARY_SUMMARY: &str = "zq-canary-summary-3";
const CANARY_ALIAS: &str = "zq-canary-alias-4";

async fn memory(cloud: &TestCloud) -> MemoryService {
    MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap()
}

async fn remember(memory: &MemoryService, value: Value) -> RememberOutcome {
    let input: RememberInput = serde_json::from_value(value).unwrap();
    memory.remember(input, "invented-cli").await.unwrap()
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

fn alder_push(device: &str) -> String {
    let record = ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: device.to_owned(),
        hlc: Hlc { ms: 10, counter: 0 },
        change: Change::NodeCreate(
            Uuid::from_u128(1),
            NodeCreate {
                v: PAYLOAD_V,
                node_type: NodeType::Theme,
                name: "Alder".into(),
                summary: None,
                created_at: 1,
            },
        ),
    };
    let changes = vec![wire::encode(&record).unwrap()];
    serde_json::to_string(&PushRequest { v: WIRE_V, changes }).unwrap()
}

async fn push_as(cloud: &TestCloud, device: &str) {
    let (_, token) = device_token(cloud, device).await;
    let reply = http(
        cloud.addr,
        "/v1/changes",
        Some(&token),
        None,
        Some(alder_push(device)),
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
}

async fn json_get(cloud: &TestCloud, cookie: &str, path: &str) -> Value {
    let reply = get(cloud.addr, path, Some(cookie)).await;
    assert_eq!(reply.status, 200, "{path}: {}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    serde_json::from_slice(&reply.body).unwrap()
}

fn items(page: &Value) -> &Vec<Value> {
    page["items"].as_array().unwrap()
}

async fn activity_requires_session(cloud: TestCloud) {
    for path in [
        "/api/activity",
        "/api/activity/facets",
        "/api/activity?bogus=1",
    ] {
        let reply = get(cloud.addr, path, None).await;
        assert_eq!(reply.status, 401, "{path}");
        assert_eq!(reply.error().error, "unauthorized");
        assert_eq!(reply.header("cache-control"), Some("no-store"));
    }
}
both_clouds!(
    activity_requires_session,
    activity_requires_session_sqlite,
    activity_requires_session_pg
);

async fn activity_full_and_filters(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    remember(
        &memory,
        json!({
            "text": "Invented note about Alder and Bea.",
            "entities": [
                {"type": "Theme", "name": "Alder"},
                {"type": "Person", "name": "Bea"}
            ],
            "links": [{"from": "Alder", "type": "related_to", "to": "Bea"}]
        }),
    )
    .await;
    push_as(&cloud, "laptop").await;
    let cookie = login(&cloud).await;

    let all = json_get(&cloud, &cookie, "/api/activity").await;
    let rows = items(&all);
    assert!(rows.len() >= 5, "{rows:?}");
    assert_eq!(all["next"], Value::Null);
    let at: Vec<i64> = rows.iter().map(|r| r["at"].as_i64().unwrap()).collect();
    assert!(at.windows(2).all(|w| w[0] >= w[1]), "{at:?}");
    let link = rows.iter().find(|r| r["entity"] == "edge").unwrap();
    assert_eq!(link["subject"]["kind"], "link");
    assert_eq!(link["subject"]["edge_type"], "related_to");
    assert_eq!(link["subject"]["src"]["name"], "Alder");
    assert_eq!(link["subject"]["dst"]["name"], "Bea");
    let doc = rows.iter().find(|r| r["entity"] == "document").unwrap();
    assert_eq!(doc["client"], "invented-cli");
    assert_eq!(doc["subject"]["kind"], "document");
    assert_eq!(doc["forgotten"], false);

    let nodes = json_get(&cloud, &cookie, "/api/activity?entity=node&op=create").await;
    assert!(items(&nodes).len() >= 3);
    assert!(
        items(&nodes)
            .iter()
            .all(|r| r["entity"] == "node" && r["op"] == "create")
    );

    let laptop = json_get(&cloud, &cookie, "/api/activity?device=laptop").await;
    assert_eq!(items(&laptop).len(), 1);
    assert_eq!(items(&laptop)[0]["subject"]["node"]["name"], "Alder");
    assert_eq!(items(&laptop)[0]["device"], "laptop");

    let by_client = json_get(&cloud, &cookie, "/api/activity?client=invented-cli").await;
    assert!(
        items(&by_client)
            .iter()
            .all(|r| r["client"] == "invented-cli")
    );
    assert!(items(&by_client).iter().any(|r| r["entity"] == "document"));
    let none = json_get(&cloud, &cookie, "/api/activity?client=nobody").await;
    assert!(items(&none).is_empty());

    let early = json_get(&cloud, &cookie, "/api/activity?from=0&to=11").await;
    assert_eq!(items(&early).len(), 1);
    assert_eq!(items(&early)[0]["at"], 10);
    let exclusive = json_get(&cloud, &cookie, "/api/activity?from=0&to=10").await;
    assert!(items(&exclusive).is_empty());
    let inclusive = json_get(&cloud, &cookie, "/api/activity?from=10&to=11").await;
    assert_eq!(items(&inclusive).len(), 1);
    let future = json_get(&cloud, &cookie, "/api/activity?from=9999999999990").await;
    assert!(items(&future).is_empty());
}
both_clouds!(
    activity_full_and_filters,
    activity_full_and_filters_sqlite,
    activity_full_and_filters_pg
);

async fn activity_paginates(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    for i in 0..30 {
        remember(
            &memory,
            json!({
                "text": format!("Invented afternoon number {i:03} with Alder."),
                "entities": [{"type": "Theme", "name": "Alder"}]
            }),
        )
        .await;
    }
    let params: ActivityParams = serde_json::from_value(json!({})).unwrap();
    let rows = cloud
        .storage
        .activity(&params.check().unwrap(), 10_000)
        .await
        .unwrap();
    assert!(rows.len() > 50, "{}", rows.len());
    let expected: Vec<i64> = rows.iter().map(|c| c.record.hlc.ms as i64).collect();

    let cookie = login(&cloud).await;
    let (mut walked, mut sizes, mut path) = (Vec::new(), Vec::new(), "/api/activity".to_owned());
    loop {
        let page = json_get(&cloud, &cookie, &path).await;
        sizes.push(items(&page).len());
        walked.extend(items(&page).iter().map(|r| r["at"].as_i64().unwrap()));
        match page["next"].as_str() {
            Some(next) => path = format!("/api/activity?before={next}"),
            None => break,
        }
    }
    assert_eq!(walked, expected);
    assert_eq!(sizes[0], 50);
    assert!(sizes.iter().all(|n| *n <= 50 && *n > 0), "{sizes:?}");
}
both_clouds!(
    activity_paginates,
    activity_paginates_sqlite,
    activity_paginates_pg
);

async fn activity_never_leaks_text(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let dead = remember(
        &memory,
        json!({
            "text": format!("Invented forgotten note {CANARY_FORGOTTEN}."),
            "entities": [{"type": "Person", "name": "Bea"}]
        }),
    )
    .await
    .document
    .unwrap()
    .handle;
    let live = remember(
        &memory,
        json!({
            "text": format!("Invented live note {CANARY_DOC} about Alder."),
            "entities": [{"type": "Theme", "name": "Alder",
                          "aliases": [CANARY_ALIAS], "summary": CANARY_SUMMARY}]
        }),
    )
    .await
    .document
    .unwrap()
    .handle;
    forget(&memory, &dead).await;
    let cookie = login(&cloud).await;

    let mut bodies = Vec::new();
    let mut path = "/api/activity".to_owned();
    loop {
        let reply = get(cloud.addr, &path, Some(&cookie)).await;
        assert_eq!(reply.status, 200);
        let page: Value = serde_json::from_slice(&reply.body).unwrap();
        bodies.push(reply.text());
        match page["next"].as_str() {
            Some(next) => path = format!("/api/activity?before={next}"),
            None => break,
        }
    }
    bodies.push(
        get(cloud.addr, "/api/activity/facets", Some(&cookie))
            .await
            .text(),
    );
    for body in &bodies {
        for canary in [CANARY_FORGOTTEN, CANARY_DOC, CANARY_SUMMARY, CANARY_ALIAS] {
            assert!(!body.contains(canary), "{canary} in {body}");
        }
    }

    let page = json_get(&cloud, &cookie, "/api/activity").await;
    let redact = items(&page).iter().find(|r| r["op"] == "redact").unwrap();
    assert_eq!(redact["forgotten"], true);
    assert_eq!(redact["entity"], "document");
    assert_eq!(redact["subject"], Value::Null);
    let docs: Vec<&Value> = items(&page)
        .iter()
        .filter(|r| r["entity"] == "document" && r["op"] == "create")
        .collect();
    assert_eq!(docs.len(), 2);
    let scrubbed = docs.iter().find(|r| r["forgotten"] == true).unwrap();
    assert_eq!(scrubbed["subject"], Value::Null);
    assert_eq!(scrubbed["client"], Value::Null);
    let alive = docs.iter().find(|r| r["forgotten"] == false).unwrap();
    assert_eq!(alive["subject"]["document"]["handle"], live.as_str());
}
both_clouds!(
    activity_never_leaks_text,
    activity_never_leaks_text_sqlite,
    activity_never_leaks_text_pg
);

async fn activity_invalid_params_400(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let long = "x".repeat(65);
    for path in [
        "/api/activity?entity=bogus".to_owned(),
        "/api/activity?op=bogus".to_owned(),
        "/api/activity?bogus=1".to_owned(),
        "/api/activity?from=5&to=5".to_owned(),
        "/api/activity?from=-1".to_owned(),
        "/api/activity?before=garbage".to_owned(),
        "/api/activity?from=abc".to_owned(),
        format!("/api/activity?device={long}"),
        format!("/api/activity?client={long}"),
    ] {
        let reply = get(cloud.addr, &path, Some(&cookie)).await;
        assert_eq!(reply.status, 400, "{path}");
        assert_eq!(reply.error().error, "invalid", "{path}");
        assert_eq!(reply.header("cache-control"), Some("no-store"));
    }
}
both_clouds!(
    activity_invalid_params_400,
    activity_invalid_params_400_sqlite,
    activity_invalid_params_400_pg
);

async fn facets_names_after_push(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    remember(
        &memory,
        json!({"text": "Invented note.", "entities": [{"type": "Theme", "name": "Alder"}]}),
    )
    .await;
    push_as(&cloud, "laptop").await;
    let cookie = login(&cloud).await;
    let facets = json_get(&cloud, &cookie, "/api/activity/facets").await;
    let devices = facets["devices"].as_array().unwrap();
    let find = |id: &str| devices.iter().find(|d| d["id"] == id).cloned().unwrap();
    assert_eq!(find("laptop")["name"], "laptop");
    assert_eq!(find("cloud")["name"], Value::Null);
    assert_eq!(facets["clients"], json!(["invented-cli"]));
}
both_clouds!(
    facets_names_after_push,
    facets_names_after_push_sqlite,
    facets_names_after_push_pg
);
