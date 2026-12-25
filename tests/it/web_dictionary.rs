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

async fn dictionary(cloud: &TestCloud, cookie: &str, query: &str) -> Value {
    let reply = get(cloud.addr, &format!("/api/dictionary{query}"), Some(cookie)).await;
    assert_eq!(reply.status, 200, "{query}: {}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    serde_json::from_slice(&reply.body).unwrap()
}

fn names(v: &Value) -> Vec<String> {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap().to_owned())
        .collect()
}

fn whole(items: Value) -> Value {
    let total = items.as_array().unwrap().len();
    json!({"items": items, "total": total, "next": null, "prev": null})
}

async fn dictionary_requires_session(cloud: TestCloud) {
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
        for path in ["/api/dictionary?q=vega", "/api/dictionary?extra=1"] {
            let reply = get(cloud.addr, path, session).await;
            assert_eq!(reply.status, 401, "{path}");
            assert_eq!(reply.error().error, "unauthorized");
        }
    }
}
both_clouds!(
    dictionary_requires_session,
    dictionary_requires_session_sqlite,
    dictionary_requires_session_pg
);

async fn dictionary_invalid_params_400(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let cursor = "1.0190f3a2000070008000000000000001.alder";
    let cases = [
        "q=".to_owned(),
        "q=%20%20".to_owned(),
        "q=%CC%81".to_owned(),
        "q=a%00".to_owned(),
        format!("q={}", "a".repeat(201)),
        "q=a&q=b".to_owned(),
        "q=a&extra=1".to_owned(),
        "after=nope".to_owned(),
        "before=1.0190f3a2000070008000000000000001".to_owned(),
        format!("after={cursor}&before={cursor}"),
    ];
    for qs in cases {
        let reply = get(cloud.addr, &format!("/api/dictionary?{qs}"), Some(&cookie)).await;
        assert_eq!(reply.status, 400, "{qs}");
        assert_eq!(reply.error().error, "invalid", "{qs}");
    }
    assert_eq!(dictionary(&cloud, &cookie, "").await, whole(json!([])));
}
both_clouds!(
    dictionary_invalid_params_400,
    dictionary_invalid_params_400_sqlite,
    dictionary_invalid_params_400_pg
);

async fn dictionary_entries_and_shared_alias(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let long = "m".repeat(2_000);
    let out = remember(
        &memory,
        json!([
            {"type": "Term", "name": "Lantern talk", "summary": long},
            {"type": "Person", "name": "Ada Ríos", "summary": "A neighbour.",
             "aliases": ["Sparrow", "la Vecina"]},
            {"type": "Person", "name": "Bruno Pol"}
        ]),
    )
    .await;
    let places = remember(
        &memory,
        json!([
            {"type": "Place", "name": "Cedar Nook", "aliases": ["Sparrow"]},
            {"type": "Theme", "name": "Flight", "aliases": ["sparrow", "Sparrows"]}
        ]),
    )
    .await;
    let [term, ada] = [&out.nodes[0].handle, &out.nodes[1].handle];
    let [nook, flight] = [&places.nodes[0].handle, &places.nodes[1].handle];
    assert!(ada != nook && ada != flight && nook != flight);
    let cookie = login(&cloud).await;

    let ada = json!({"handle": ada, "name": "Ada Ríos", "node_type": "Person",
        "aliases": ["la Vecina", "Sparrow"], "summary": "A neighbour."});
    let nook = json!({"handle": nook, "name": "Cedar Nook", "node_type": "Place",
        "aliases": ["Sparrow"], "summary": null});
    let flight = json!({"handle": flight, "name": "Flight", "node_type": "Theme",
        "aliases": ["sparrow", "Sparrows"], "summary": null});
    let term = json!({"handle": term, "name": "Lantern talk", "node_type": "Term",
        "aliases": [], "summary": long});
    assert_eq!(
        dictionary(&cloud, &cookie, "").await,
        whole(json!([ada, nook, flight, term]))
    );
    assert_eq!(
        dictionary(&cloud, &cookie, "?q=SPARR%C3%93W").await,
        whole(json!([ada, nook, flight]))
    );
    assert_eq!(
        dictionary(&cloud, &cookie, "?q=rios").await,
        whole(json!([ada]))
    );
    assert_eq!(
        dictionary(&cloud, &cookie, "?q=bruno").await,
        whole(json!([]))
    );
}
both_clouds!(
    dictionary_entries_and_shared_alias,
    dictionary_entries_and_shared_alias_sqlite,
    dictionary_entries_and_shared_alias_pg
);

async fn dictionary_percent_and_underscore_are_literal(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    remember(
        &memory,
        json!([
            {"type": "Term", "name": "Half % tide"},
            {"type": "Term", "name": "Plain", "aliases": ["snake_case"]},
            {"type": "Term", "name": "Other"}
        ]),
    )
    .await;
    let cookie = login(&cloud).await;
    let percent = dictionary(&cloud, &cookie, "?q=%25").await;
    assert_eq!(names(&percent), ["Half % tide"]);
    assert_eq!(percent["total"], 1);
    let underscore = dictionary(&cloud, &cookie, "?q=_").await;
    assert_eq!(names(&underscore), ["Plain"]);
    assert_eq!(underscore["total"], 1);
}
both_clouds!(
    dictionary_percent_and_underscore_are_literal,
    dictionary_percent_and_underscore_are_literal_sqlite,
    dictionary_percent_and_underscore_are_literal_pg
);

async fn dictionary_pages_both_ways(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    for batch in [0..30, 30..55] {
        let terms: Vec<Value> = batch
            .map(|n| json!({"type": "Term", "name": format!("Reed {n:02}")}))
            .collect();
        remember(&memory, json!(terms)).await;
    }
    remember(&memory, json!([{"type": "Term", "name": "Outside"}])).await;
    let cookie = login(&cloud).await;
    let all: Vec<String> = (0..55).map(|n| format!("Reed {n:02}")).collect();

    let first = dictionary(&cloud, &cookie, "?q=reed").await;
    assert_eq!(names(&first), all[..50]);
    assert_eq!(
        (&first["total"], &first["prev"]),
        (&json!(55), &Value::Null)
    );
    let cursor = first["next"].as_str().unwrap().replace(' ', "%20");
    let second = dictionary(&cloud, &cookie, &format!("?q=reed&after={cursor}")).await;
    assert_eq!(names(&second), all[50..]);
    assert_eq!(
        (&second["total"], &second["next"]),
        (&json!(55), &Value::Null)
    );
    let cursor = second["prev"].as_str().unwrap().replace(' ', "%20");
    let back = dictionary(&cloud, &cookie, &format!("?q=reed&before={cursor}")).await;
    assert_eq!(back, first);
}
both_clouds!(
    dictionary_pages_both_ways,
    dictionary_pages_both_ways_sqlite,
    dictionary_pages_both_ways_pg
);

async fn dictionary_drops_forgotten(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let out = remember(
        &memory,
        json!([{"type": "Term", "name": "Alder", "aliases": ["Aliso"]}]),
    )
    .await;
    let cookie = login(&cloud).await;
    assert_eq!(names(&dictionary(&cloud, &cookie, "").await), ["Alder"]);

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
    for query in ["", "?q=aliso"] {
        assert_eq!(dictionary(&cloud, &cookie, query).await, whole(json!([])));
    }
}
both_clouds!(
    dictionary_drops_forgotten,
    dictionary_drops_forgotten_sqlite,
    dictionary_drops_forgotten_pg
);

async fn dictionary_old_name_finds_survivor(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let out = remember(
        &memory,
        json!([{"type": "Term", "name": "Juniper"}, {"type": "Term", "name": "Basalt"}]),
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

    let found = dictionary(&cloud, &cookie, &format!("?q={loser}")).await;
    assert_eq!(names(&found), [survivor]);
    assert_eq!(found["total"], 1);
    assert_eq!(found["items"][0]["aliases"], json!([loser]));
}
both_clouds!(
    dictionary_old_name_finds_survivor,
    dictionary_old_name_finds_survivor_sqlite,
    dictionary_old_name_finds_survivor_pg
);
