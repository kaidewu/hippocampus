use crate::common;

use std::sync::Arc;

use common::web::{get, login};
use common::{TestCloud, both_clouds};
use hippocampus::schemas::RememberInput;
use hippocampus::services::{MemoryService, SemanticService};
use serde_json::{Value, json};

async fn seed(cloud: &TestCloud) {
    let memory = MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let docs = [
        (
            "emberlight notes: marlowe studio shelves",
            "user",
            "invented-cli-a",
            "en",
            "2025-03",
            json!({"type": "Place", "name": "Marlowe Harbor", "summary": "An invented marlowe harbor."}),
        ),
        (
            "driftwood notes: marlowe quiet morning",
            "agent",
            "invented-cli-b",
            "es",
            "2025-03-14",
            json!({"type": "Theme", "name": "Marlowe Tide", "summary": "An invented marlowe theme."}),
        ),
        (
            "quartzvale notes: marlowe old ledger",
            "agent",
            "invented-cli-a",
            "en",
            "2024",
            json!({"type": "Item", "name": "Marlowe Ledger", "summary": "An invented marlowe item."}),
        ),
    ];
    for (text, author, client, lang, date, entity) in docs {
        let input: RememberInput = serde_json::from_value(json!({
            "text": text, "author": author, "lang": lang,
            "occurred_at": date, "entities": [entity]
        }))
        .unwrap();
        memory.remember(input, client).await.unwrap();
    }
}

async fn query(cloud: &TestCloud, cookie: &str, qs: &str) -> Value {
    let reply = get(cloud.addr, &format!("/api/search?{qs}"), Some(cookie)).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    serde_json::from_slice(&reply.body).unwrap()
}

fn doc_tags(v: &Value) -> Vec<&'static str> {
    let tags = ["emberlight", "driftwood", "quartzvale"];
    let docs = v["docs"].as_array().unwrap();
    tags.into_iter()
        .filter(|t| {
            docs.iter()
                .any(|d| d["excerpt"].as_str().unwrap().contains(t))
        })
        .collect()
}

fn node_names(v: &Value) -> Vec<String> {
    let mut names: Vec<String> = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    names
}

async fn setup(cloud: &TestCloud) -> (String, Value) {
    seed(cloud).await;
    let cookie = login(cloud).await;
    let all = query(cloud, &cookie, "q=marlowe").await;
    assert_eq!(doc_tags(&all), ["emberlight", "driftwood", "quartzvale"]);
    assert_eq!(node_names(&all).len(), 3, "{all}");
    (cookie, all)
}

async fn search_requires_session(cloud: TestCloud) {
    seed(&cloud).await;
    let bad = get(cloud.addr, "/api/search?extra=1", None).await;
    assert_eq!(bad.status, 401);
    assert_eq!(bad.error().error, "unauthorized");
    assert_eq!(
        get(cloud.addr, "/api/search?q=marlowe", None).await.status,
        401
    );
    let cookie = login(&cloud).await;
    let ok = get(cloud.addr, "/api/search?q=marlowe", Some(&cookie)).await;
    assert_eq!(ok.status, 200);
}
both_clouds!(
    search_requires_session,
    search_requires_session_sqlite,
    search_requires_session_pg
);

async fn search_by_type(cloud: TestCloud) {
    let (cookie, all) = setup(&cloud).await;
    let only = query(&cloud, &cookie, "q=marlowe&type=Place").await;
    assert_eq!(node_names(&only), ["Marlowe Harbor"]);
    assert_eq!(only["docs"], all["docs"]);
}
both_clouds!(search_by_type, search_by_type_sqlite, search_by_type_pg);

async fn search_by_author(cloud: TestCloud) {
    let (cookie, all) = setup(&cloud).await;
    let only = query(&cloud, &cookie, "q=marlowe&author=user").await;
    assert_eq!(doc_tags(&only), ["emberlight"]);
    assert_eq!(only["nodes"], all["nodes"]);
}
both_clouds!(
    search_by_author,
    search_by_author_sqlite,
    search_by_author_pg
);

async fn search_by_client(cloud: TestCloud) {
    let (cookie, all) = setup(&cloud).await;
    let only = query(&cloud, &cookie, "q=marlowe&client=invented-cli-b").await;
    assert_eq!(doc_tags(&only), ["driftwood"]);
    assert_eq!(only["nodes"], all["nodes"]);
}
both_clouds!(
    search_by_client,
    search_by_client_sqlite,
    search_by_client_pg
);

async fn search_by_lang(cloud: TestCloud) {
    let (cookie, all) = setup(&cloud).await;
    let only = query(&cloud, &cookie, "q=marlowe&lang=es").await;
    assert_eq!(doc_tags(&only), ["driftwood"]);
    assert_eq!(only["nodes"], all["nodes"]);
}
both_clouds!(search_by_lang, search_by_lang_sqlite, search_by_lang_pg);

async fn search_by_date_overlap(cloud: TestCloud) {
    let (cookie, all) = setup(&cloud).await;
    let qs = "q=marlowe&from=2025-03-10&to=2025-03-20";
    let only = query(&cloud, &cookie, qs).await;
    assert_eq!(doc_tags(&only), ["emberlight", "driftwood"]);
    assert_eq!(only["nodes"], all["nodes"]);
}
both_clouds!(
    search_by_date_overlap,
    search_by_date_overlap_sqlite,
    search_by_date_overlap_pg
);

async fn search_filters_combine(cloud: TestCloud) {
    let (cookie, _) = setup(&cloud).await;
    let agent = query(&cloud, &cookie, "q=marlowe&author=agent").await;
    assert_eq!(doc_tags(&agent), ["driftwood", "quartzvale"]);
    let both = query(&cloud, &cookie, "q=marlowe&author=agent&lang=en").await;
    assert_eq!(doc_tags(&both), ["quartzvale"]);
}
both_clouds!(
    search_filters_combine,
    search_filters_combine_sqlite,
    search_filters_combine_pg
);

async fn search_invalid_params_400(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let long = "a".repeat(1_001);
    let cases = [
        "".to_owned(),
        "q=%20%20".to_owned(),
        format!("q={long}"),
        "q=a&extra=1".to_owned(),
        "q=a&type=place".to_owned(),
        "q=a&type=".to_owned(),
        "q=a&lang=eng".to_owned(),
        "q=a&author=robot".to_owned(),
        "q=a&from=2026-13-01".to_owned(),
        "q=a&from=2026-08-10&to=2026-08-09".to_owned(),
        "q=a&client=%07".to_owned(),
        "q=a&lang=en&lang=es".to_owned(),
    ];
    for qs in cases {
        let reply = get(cloud.addr, &format!("/api/search?{qs}"), Some(&cookie)).await;
        assert_eq!(reply.status, 400, "{qs}");
        assert_eq!(reply.error().error, "invalid", "{qs}");
    }
}
both_clouds!(
    search_invalid_params_400,
    search_invalid_params_400_sqlite,
    search_invalid_params_400_pg
);

async fn search_response_shape(cloud: TestCloud) {
    let (cookie, _) = setup(&cloud).await;
    let reply = get(cloud.addr, "/api/search?q=marlowe", Some(&cookie)).await;
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    let v: Value = serde_json::from_slice(&reply.body).unwrap();
    assert!(v["nodes"][0]["handle"].as_str().unwrap().starts_with("n:"));
    assert!(v["nodes"][0]["node_type"].is_string());
    assert!(v["beyond_caps"].is_u64() && v["semantic"].is_string());
    for d in v["docs"].as_array().unwrap() {
        assert!(d["handle"].as_str().unwrap().starts_with("d:"));
        assert!(d["excerpt"].as_str().unwrap().chars().count() <= 322);
        assert!(d.get("text").is_none());
        for key in ["author", "client", "lang", "date", "kind", "node_names"] {
            assert!(!d[key].is_null(), "{key}");
        }
    }
}
both_clouds!(
    search_response_shape,
    search_response_shape_sqlite,
    search_response_shape_pg
);

async fn search_exact_name_ranks_first(cloud: TestCloud) {
    let (cookie, _) = setup(&cloud).await;
    for name in ["Marlowe Harbor", "Marlowe Tide", "Marlowe Ledger"] {
        let found = query(&cloud, &cookie, &format!("q={}", name.replace(' ', "%20"))).await;
        assert_eq!(found["nodes"][0]["name"], name, "{found}");
    }
}
both_clouds!(
    search_exact_name_ranks_first,
    search_exact_name_ranks_first_sqlite,
    search_exact_name_ranks_first_pg
);

async fn search_document_only_match(cloud: TestCloud) {
    seed(&cloud).await;
    let memory = MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input: RememberInput =
        serde_json::from_value(json!({"text": "An invented note about zinnwort."})).unwrap();
    memory.remember(input, "invented-cli-a").await.unwrap();
    let cookie = login(&cloud).await;
    let found = query(&cloud, &cookie, "q=zinnwort").await;
    let docs = found["docs"].as_array().unwrap();
    assert_eq!(docs.len(), 1, "{found}");
    assert!(docs[0]["excerpt"].as_str().unwrap().contains("zinnwort"));
    assert_eq!(found["nodes"], json!([]), "{found}");
}
both_clouds!(
    search_document_only_match,
    search_document_only_match_sqlite,
    search_document_only_match_pg
);

async fn facets_lists_clients_and_langs(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let empty = get(cloud.addr, "/api/search/facets", Some(&cookie)).await;
    assert_eq!(empty.status, 200);
    let v: Value = serde_json::from_slice(&empty.body).unwrap();
    assert_eq!(v, json!({"clients": [], "langs": []}));
    seed(&cloud).await;
    let reply = get(cloud.addr, "/api/search/facets", Some(&cookie)).await;
    let v: Value = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(
        v,
        json!({"clients": ["invented-cli-a", "invented-cli-b"], "langs": ["en", "es"]})
    );
}
both_clouds!(
    facets_lists_clients_and_langs,
    facets_lists_clients_and_langs_sqlite,
    facets_lists_clients_and_langs_pg
);

#[tokio::test]
async fn facets_requires_session() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = common::spawn_cloud(dir.path()).await;
    let reply = get(cloud.addr, "/api/search/facets", None).await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.error().error, "unauthorized");
}
