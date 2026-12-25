use crate::common;

use std::collections::HashSet;
use std::sync::Arc;

use common::web::{get, login};
use common::{TestCloud, both_clouds};
use hippocampus::domain::change::{Change, ChangeRecord, ConversationSet, PAYLOAD_V};
use hippocampus::domain::transcript;
use hippocampus::domain::{Hlc, NodeType, conversation_id, handle_key};
use hippocampus::schemas::{
    FORGET_V, ForgetConversationRequest, ForgetConversationResponse, RecallInput, RememberInput,
};
use hippocampus::services::{MemoryService, RecallService, SemanticService};
use hippocampus::storage::{NewConversation, NewNode};
use serde_json::{Value, json};
use uuid::Uuid;

const SEEDED: usize = 55;
const TYPES: [&str; 3] = ["Person", "Place", "Theme"];

async fn memory(cloud: &TestCloud) -> MemoryService {
    MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap()
}

async fn remember(memory: &MemoryService, value: Value) {
    let input: RememberInput = serde_json::from_value(value).unwrap();
    memory.remember(input, "invented-cli").await.unwrap();
}

async fn seed_library(cloud: &TestCloud) {
    let memory = memory(cloud).await;
    for i in 0..SEEDED {
        remember(
            &memory,
            json!({
                "text": format!("Library fixture {i:03}: invented afternoon number {i}."),
                "kind": if i % 2 == 0 { "journal" } else { "reflection" },
                "author": if i % 3 == 0 { "user" } else { "agent" },
                "lang": "en",
                "occurred_at": format!("2026-01-{:02}", 1 + i % 28),
                "entities": [{"type": TYPES[i % 3], "name": format!("Entity {i:03}"),
                              "summary": format!("Invented summary {i}.")}]
            }),
        )
        .await;
    }
}

fn conv_ms(i: usize) -> i64 {
    1_700_000_000_000 + i as i64 * 60_000
}

fn conv_id(i: usize) -> Uuid {
    Uuid::from_u128(0x0190_f3a2_0000_7000_8000_0000_0000_0000 + i as u128)
}

async fn seed_conversations(cloud: &TestCloud, n: usize) {
    let mut tx = cloud.storage.begin_write().await.unwrap();
    for i in 0..n {
        tx.insert_conversation(&NewConversation {
            id: conv_id(i),
            client: "invented-cc".into(),
            external_id: format!("session-{i:03}"),
            title: format!("Invented session {i:03}"),
            text: format!(
                "### 🧑 User\n\nInvented question {i}\n\n### 🤖 Assistant\n\nInvented answer {i}\n"
            ),
            project: None,
            started_at: Some(conv_ms(i)),
            ended_at: None,
            msg_count: Some(2),
            raw_sha256: None,
            at_ms: conv_ms(i),
        })
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
}

async fn json_get(cloud: &TestCloud, cookie: &str, path: &str) -> Value {
    let reply = get(cloud.addr, path, Some(cookie)).await;
    assert_eq!(reply.status, 200, "{path}: {}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    serde_json::from_slice(&reply.body).unwrap()
}

fn strings(page: &Value, key: &str) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i[key].as_str().unwrap().to_owned())
        .collect()
}

fn enc(raw: &str) -> String {
    raw.bytes()
        .map(|b| match b {
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

async fn walk(cloud: &TestCloud, cookie: &str, base: &str, key: &str) -> Vec<Vec<String>> {
    let sep = if base.contains('?') { '&' } else { '?' };
    let mut pages = Vec::new();
    let mut path = base.to_owned();
    loop {
        let page = json_get(cloud, cookie, &path).await;
        pages.push(strings(&page, key));
        assert!(pages.len() <= 10, "cursor walk does not terminate");
        match page["next"].as_str() {
            Some(next) => path = format!("{base}{sep}after={}", enc(next)),
            None => return pages,
        }
    }
}

async fn library_requires_session(cloud: TestCloud) {
    for path in [
        "/api/library/nodes?bogus=1",
        "/api/library/documents?after=x&before=y",
        "/api/conversations?sort=1",
        "/api/conversations/not-a-uuid",
        "/api/conversations/0190f3a2-0000-7000-8000-000000000001",
    ] {
        let reply = get(cloud.addr, path, None).await;
        assert_eq!(reply.status, 401, "{path}");
        assert_eq!(reply.error().error, "unauthorized");
    }
    let cookie = login(&cloud).await;
    for path in [
        "/api/library/nodes",
        "/api/library/documents",
        "/api/conversations",
    ] {
        assert_eq!(get(cloud.addr, path, Some(&cookie)).await.status, 200);
    }
}
both_clouds!(
    library_requires_session,
    library_requires_session_sqlite,
    library_requires_session_pg
);

async fn nodes_walk_all_pages(cloud: TestCloud) {
    seed_library(&cloud).await;
    let cookie = login(&cloud).await;
    let pages = walk(&cloud, &cookie, "/api/library/nodes", "handle").await;
    assert_eq!(pages.iter().map(Vec::len).collect::<Vec<_>>(), [50, 5]);
    let all: Vec<&String> = pages.iter().flatten().collect();
    assert_eq!(all.iter().collect::<HashSet<_>>().len(), SEEDED);
    assert!(all.iter().all(|h| h.starts_with("n:")));
    let first = json_get(&cloud, &cookie, "/api/library/nodes").await;
    assert_eq!(first["total"], SEEDED);
    assert_eq!(first["prev"], Value::Null);
    let names = strings(&first, "name");
    assert_eq!(names[0], "Entity 000");
    assert!(
        names
            .windows(2)
            .all(|w| w[0].to_lowercase() <= w[1].to_lowercase())
    );

    let next = first["next"].as_str().unwrap();
    let second = json_get(
        &cloud,
        &cookie,
        &format!("/api/library/nodes?after={}", enc(next)),
    )
    .await;
    assert_eq!(second["items"].as_array().unwrap().len(), 5);
    assert_eq!(second["next"], Value::Null);
    let prev = second["prev"].as_str().unwrap();
    let back = json_get(
        &cloud,
        &cookie,
        &format!("/api/library/nodes?before={}", enc(prev)),
    )
    .await;
    assert_eq!(back["items"], first["items"]);
    assert_eq!(back["prev"], Value::Null);
    assert!(back["next"].is_string());
}
both_clouds!(
    nodes_walk_all_pages,
    nodes_walk_all_pages_sqlite,
    nodes_walk_all_pages_pg
);

async fn nodes_type_filter_and_sorts(cloud: TestCloud) {
    seed_library(&cloud).await;
    let cookie = login(&cloud).await;
    let place = json_get(&cloud, &cookie, "/api/library/nodes?type=Place").await;
    assert_eq!(place["total"], (0..SEEDED).filter(|i| i % 3 == 1).count());
    assert!(
        place["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["node_type"] == "Place")
    );
    let newest = walk(&cloud, &cookie, "/api/library/nodes?sort=newest", "name").await;
    let oldest = walk(&cloud, &cookie, "/api/library/nodes?sort=oldest", "name").await;
    let newest: Vec<String> = newest.into_iter().flatten().collect();
    let mut oldest: Vec<String> = oldest.into_iter().flatten().collect();
    assert_eq!(newest.len(), SEEDED);
    assert_eq!(newest.first().unwrap(), "Entity 054");
    oldest.reverse();
    assert_eq!(newest, oldest);
}
both_clouds!(
    nodes_type_filter_and_sorts,
    nodes_type_filter_and_sorts_sqlite,
    nodes_type_filter_and_sorts_pg
);

async fn documents_filters(cloud: TestCloud) {
    seed_library(&cloud).await;
    let cookie = login(&cloud).await;
    let all = json_get(&cloud, &cookie, "/api/library/documents").await;
    assert_eq!(all["total"], SEEDED);
    let journal = json_get(&cloud, &cookie, "/api/library/documents?kind=journal").await;
    assert_eq!(journal["total"], (0..SEEDED).filter(|i| i % 2 == 0).count());
    let user = json_get(&cloud, &cookie, "/api/library/documents?author=user").await;
    assert_eq!(user["total"], (0..SEEDED).filter(|i| i % 3 == 0).count());
    assert!(
        user["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["author"] == "user")
    );
    let ranged = json_get(
        &cloud,
        &cookie,
        "/api/library/documents?from=2026-01-05&to=2026-01-06",
    )
    .await;
    assert!(ranged["total"].as_u64().unwrap() < SEEDED as u64);
    let dates = strings(&ranged, "date");
    assert!(!dates.is_empty());
    assert!(dates.iter().all(|d| d == "2026-01-05" || d == "2026-01-06"));
    let oldest = json_get(&cloud, &cookie, "/api/library/documents?sort=oldest").await;
    assert_eq!(strings(&oldest, "date")[0], "2026-01-01");
    assert_eq!(strings(&all, "date")[0], "2026-01-28");
    let walked = walk(&cloud, &cookie, "/api/library/documents", "handle").await;
    let flat: HashSet<String> = walked.into_iter().flatten().collect();
    assert_eq!(flat.len(), SEEDED);
}
both_clouds!(
    documents_filters,
    documents_filters_sqlite,
    documents_filters_pg
);

async fn documents_date_filter_matches_search(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let dates = [
        Some("2025"),
        Some("2025-03"),
        Some("2025-03-14"),
        Some("2025-04-02"),
        Some("2024-12-31"),
        None,
    ];
    for (i, date) in dates.iter().enumerate() {
        let mut doc = json!({"text": format!("quokkafen note number {i}, written on its own day."),
                             "kind": "journal", "lang": "en"});
        if let Some(d) = date {
            doc["occurred_at"] = json!(d);
        }
        remember(&memory, doc).await;
    }
    let cookie = login(&cloud).await;
    let ranges = [
        ("2025-01-01", "2025-12-31"),
        ("2025-03-10", "2025-04-01"),
        ("2024-12-31", "2024-12-31"),
        ("2026-01-01", "2100-12-31"),
    ];
    for (n, (from, to)) in ranges.into_iter().enumerate() {
        let range = format!("from={from}&to={to}");
        let lib = json_get(&cloud, &cookie, &format!("/api/library/documents?{range}")).await;
        let found = json_get(&cloud, &cookie, &format!("/api/search?q=quokkafen&{range}")).await;
        let lib: HashSet<String> = strings(&lib, "handle").into_iter().collect();
        let found: HashSet<String> = found["docs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["handle"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(lib, found, "range {from}..{to}");
        if n == 0 {
            assert_eq!(lib.len(), 4);
        }
    }
}
both_clouds!(
    documents_date_filter_matches_search,
    documents_date_filter_matches_search_sqlite,
    documents_date_filter_matches_search_pg
);

async fn before_near_start_serves_first_page(cloud: TestCloud) {
    seed_conversations(&cloud, 60).await;
    let cookie = login(&cloud).await;
    let tenth = format!("{}.{}", conv_ms(50), conv_id(50).simple());
    let page = json_get(
        &cloud,
        &cookie,
        &format!("/api/conversations?before={tenth}"),
    )
    .await;
    assert_eq!(page["items"].as_array().unwrap().len(), 50);
    assert_eq!(page["prev"], Value::Null);
    assert_eq!(page["total"], 60);
    let first = json_get(&cloud, &cookie, "/api/conversations").await;
    assert_eq!(page["items"], first["items"]);
    let deep = format!("{}.{}", conv_ms(5), conv_id(5).simple());
    let page = json_get(
        &cloud,
        &cookie,
        &format!("/api/conversations?before={deep}"),
    )
    .await;
    let ids = strings(&page, "external_id");
    assert_eq!(
        (ids[0].as_str(), ids[49].as_str()),
        ("session-055", "session-006")
    );
    assert!(page["prev"].is_string() && page["next"].is_string());
}
both_clouds!(
    before_near_start_serves_first_page,
    before_near_start_serves_first_page_sqlite,
    before_near_start_serves_first_page_pg
);

async fn after_past_end_is_empty(cloud: TestCloud) {
    seed_conversations(&cloud, 3).await;
    let cookie = login(&cloud).await;
    let past = format!("0.{}", conv_id(0).simple());
    let page = json_get(&cloud, &cookie, &format!("/api/conversations?after={past}")).await;
    assert_eq!(page["items"], json!([]));
    assert_eq!((&page["next"], &page["prev"]), (&Value::Null, &Value::Null));
}
both_clouds!(
    after_past_end_is_empty,
    after_past_end_is_empty_sqlite,
    after_past_end_is_empty_pg
);

async fn conversations_list_and_detail(cloud: TestCloud) {
    seed_conversations(&cloud, 3).await;
    let cookie = login(&cloud).await;
    let list = json_get(&cloud, &cookie, "/api/conversations").await;
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[0]["external_id"], "session-002");
    for item in items {
        assert!(item.get("text").is_none() && item.get("transcript").is_none());
    }
    let id = items[0]["id"].as_str().unwrap();
    assert_eq!(id, conv_id(2).hyphenated().to_string());
    let detail = json_get(&cloud, &cookie, &format!("/api/conversations/{id}")).await;
    assert_eq!(detail["title"], "Invented session 002");
    let turns = detail["transcript"]["turns"].as_array().unwrap();
    let roles: Vec<&str> = turns.iter().map(|t| t["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["user", "assistant"]);
    assert_eq!(turns[0]["blocks"][0]["text"], "Invented question 2");
    let simple = conv_id(2).simple().to_string();
    let again = json_get(&cloud, &cookie, &format!("/api/conversations/{simple}")).await;
    assert_eq!(again, detail);
}
both_clouds!(
    conversations_list_and_detail,
    conversations_list_and_detail_sqlite,
    conversations_list_and_detail_pg
);

async fn conversation_not_found_404(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let path = format!("/api/conversations/{}", conv_id(9).hyphenated());
    let reply = get(cloud.addr, &path, Some(&cookie)).await;
    assert_eq!(reply.status, 404);
    assert_eq!(reply.error().error, "not_found");
}
both_clouds!(
    conversation_not_found_404,
    conversation_not_found_404_sqlite,
    conversation_not_found_404_pg
);

async fn forgotten_conversation_is_410(cloud: TestCloud) {
    seed_conversations(&cloud, 2).await;
    let memory = memory(&cloud).await;
    let request = |confirm| ForgetConversationRequest {
        v: FORGET_V,
        session: "session-000".into(),
        confirm,
    };
    let ForgetConversationResponse::Preview(preview) =
        memory.forget_conversation(request(None)).await.unwrap()
    else {
        panic!("expected a preview");
    };
    memory
        .forget_conversation(request(Some(preview.target_id)))
        .await
        .unwrap();
    let cookie = login(&cloud).await;
    let path = |i| format!("/api/conversations/{}", conv_id(i).hyphenated());
    let gone = get(cloud.addr, &path(0), Some(&cookie)).await;
    assert_eq!(gone.status, 410);
    assert_eq!(
        serde_json::from_slice::<Value>(&gone.body).unwrap(),
        json!({"error": "forgotten"})
    );
    let list = json_get(&cloud, &cookie, "/api/conversations").await;
    assert_eq!(strings(&list, "title"), ["Invented session 001"]);
    json_get(&cloud, &cookie, &path(1)).await;
    assert_eq!(get(cloud.addr, &path(9), Some(&cookie)).await.status, 404);
}
both_clouds!(
    forgotten_conversation_is_410,
    forgotten_conversation_is_410_sqlite,
    forgotten_conversation_is_410_pg
);

async fn conversation_bad_id_400(cloud: TestCloud) {
    assert_eq!(
        get(cloud.addr, "/api/conversations/nope", None)
            .await
            .status,
        401
    );
    let cookie = login(&cloud).await;
    let reply = get(cloud.addr, "/api/conversations/nope", Some(&cookie)).await;
    assert_eq!(reply.status, 400);
    assert_eq!(reply.error().error, "invalid");
}
both_clouds!(
    conversation_bad_id_400,
    conversation_bad_id_400_sqlite,
    conversation_bad_id_400_pg
);

async fn captured_conversation_listed_after_apply(cloud: TestCloud) {
    let raw = concat!(
        "{\"type\":\"custom-title\",\"customTitle\":\"Invented kite day\"}\n",
        "{\"type\":\"user\",\"message\":{\"content\":\"Plan an invented kite day\"},\"timestamp\":\"2026-01-02T10:00:00.000Z\"}\n",
        "{\"type\":\"assistant\",\"message\":{\"content\":\"Sure, bring string.\"},\"timestamp\":\"2026-01-02T10:00:05.000Z\"}\n",
    );
    let t = transcript::normalize(raw.as_bytes());
    let id = conversation_id("claude-code", "7f1d2c3b-0a4e-4c5d-9e8f-112233445566");
    let set = ConversationSet {
        v: PAYLOAD_V,
        client: "claude-code".into(),
        external_id: "7f1d2c3b-0a4e-4c5d-9e8f-112233445566".into(),
        title: t.title,
        text: t.text,
        project: None,
        started_at: t.started_at,
        ended_at: t.ended_at,
        msg_count: Some(t.turns),
        raw_sha256: None,
        created_at: 1_767_000_000_000,
    };
    let record = ChangeRecord {
        change_id: id,
        device_id: "invented-device".into(),
        hlc: Hlc {
            ms: 1_767_000_000_000,
            counter: 0,
        },
        change: Change::ConversationSet(id, set),
    };
    memory(&cloud).await.apply(&[record]).await.unwrap();
    let cookie = login(&cloud).await;
    let list = json_get(&cloud, &cookie, "/api/conversations").await;
    assert_eq!(list["total"], 1);
    assert_eq!(
        list["items"][0]["external_id"],
        "7f1d2c3b-0a4e-4c5d-9e8f-112233445566"
    );
    assert_eq!(list["items"][0]["title"], "Invented kite day");
    let detail = json_get(&cloud, &cookie, &format!("/api/conversations/{id}")).await;
    let turns = detail["transcript"]["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0]["role"], "user");
    assert_eq!(turns[1]["blocks"][0]["text"], "Sure, bring string.");
}
both_clouds!(
    captured_conversation_listed_after_apply,
    captured_conversation_listed_after_apply_sqlite,
    captured_conversation_listed_after_apply_pg
);

async fn conversations_not_in_recall(cloud: TestCloud) {
    remember(
        &memory(&cloud).await,
        json!({"text": "Visible note about invented gardening.", "lang": "en"}),
    )
    .await;
    let mut tx = cloud.storage.begin_write().await.unwrap();
    tx.insert_conversation(&NewConversation {
        id: conv_id(1),
        client: "invented-cc".into(),
        external_id: "session-canary".into(),
        title: "Invented canary session".into(),
        text: "### 🧑 User\n\nzqxwombatcanary is only here\n".into(),
        project: None,
        started_at: Some(conv_ms(1)),
        ended_at: None,
        msg_count: Some(1),
        raw_sha256: None,
        at_ms: conv_ms(1),
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let cookie = login(&cloud).await;
    let hit = json_get(&cloud, &cookie, "/api/search?q=gardening").await;
    assert_eq!(hit["docs"].as_array().unwrap().len(), 1);
    let miss = json_get(&cloud, &cookie, "/api/search?q=zqxwombatcanary").await;
    assert_eq!(miss["docs"], json!([]));
    assert_eq!(miss["nodes"], json!([]));
    let recall = RecallService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let out = recall
        .recall(RecallInput {
            query: "zqxwombatcanary".into(),
            focus: Vec::new(),
            max_chars: None,
        })
        .await
        .unwrap();
    assert!(out.nodes.is_empty() && out.docs.is_empty());
}
both_clouds!(
    conversations_not_in_recall,
    conversations_not_in_recall_sqlite,
    conversations_not_in_recall_pg
);

async fn invalid_params_400(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let id = format!("0.{}", conv_id(1).simple());
    let bad = [
        "/api/library/nodes?extra=1".to_owned(),
        "/api/library/nodes?type=place".to_owned(),
        "/api/library/nodes?sort=nope".to_owned(),
        "/api/library/nodes?sort=newest&sort=oldest".to_owned(),
        "/api/library/nodes?after=garbage".to_owned(),
        format!("/api/library/nodes?sort=newest&after={id}.text"),
        format!("/api/library/nodes?after={id}"),
        format!("/api/library/nodes?sort=newest&after={id}&before={id}"),
        "/api/library/documents?kind=Journal".to_owned(),
        "/api/library/documents?author=bot".to_owned(),
        "/api/library/documents?from=2026-13-01".to_owned(),
        "/api/library/documents?from=2026-03-02&to=2026-03-01".to_owned(),
        "/api/library/documents?q=x".to_owned(),
        format!("/api/library/documents?after={id}"),
        "/api/conversations?type=Place".to_owned(),
        format!("/api/conversations?after={id}.x"),
    ];
    for path in bad {
        let reply = get(cloud.addr, &path, Some(&cookie)).await;
        assert_eq!(reply.status, 400, "{path}");
        assert_eq!(reply.error().error, "invalid", "{path}");
    }
}
both_clouds!(
    invalid_params_400,
    invalid_params_400_sqlite,
    invalid_params_400_pg
);

async fn response_shapes(cloud: TestCloud) {
    remember(
        &memory(&cloud).await,
        json!({
            "text": format!("{}\nsecond line", "long ".repeat(60)),
            "lang": "en",
            "entities": [{"type": "Theme", "name": "Shape Probe", "summary": "s".repeat(400)}]
        }),
    )
    .await;
    let cookie = login(&cloud).await;
    let docs = json_get(&cloud, &cookie, "/api/library/documents").await;
    let doc = &docs["items"][0];
    assert!(doc["preview"].as_str().unwrap().chars().count() <= 121);
    assert!(doc.get("text").is_none() && doc.get("head").is_none());
    let nodes = json_get(&cloud, &cookie, "/api/library/nodes").await;
    assert!(
        nodes["items"][0]["summary"]
            .as_str()
            .unwrap()
            .chars()
            .count()
            <= 161
    );
}
both_clouds!(response_shapes, response_shapes_sqlite, response_shapes_pg);

async fn index_lists_pages_beyond_the_graph_cap(cloud: TestCloud) {
    let mut ids: Vec<Uuid> = (0..1001).map(|_| Uuid::now_v7()).collect();
    ids.sort_by_key(handle_key);
    let mut tx = cloud.storage.begin_write().await.unwrap();
    for (i, id) in ids.iter().enumerate() {
        let node_type = match i {
            1000 => NodeType::Theme,
            _ if i % 3 == 0 => NodeType::Place,
            _ => NodeType::Person,
        };
        tx.insert_node(&NewNode {
            id: *id,
            handle_key: handle_key(id),
            node_type,
            name: format!("Capped {i:04}"),
            name_norm: format!("capped {i:04}"),
            summary: None,
            at_ms: 1_765_000_000_000 + i as i64,
        })
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    let cookie = login(&cloud).await;

    let graph = json_get(&cloud, &cookie, "/api/graph").await;
    assert_eq!(graph["total"], 1001);
    let drawn = graph["nodes"].as_array().unwrap();
    assert_eq!(drawn.len(), 1000);
    assert!(drawn.iter().all(|n| n["name"] != "Capped 1000"));
    let left_out = json_get(&cloud, &cookie, "/api/library/nodes?type=Theme").await;
    assert_eq!(strings(&left_out, "name"), ["Capped 1000"]);

    let base = "/api/library/nodes?type=Place";
    let first = json_get(&cloud, &cookie, base).await;
    let after = enc(first["next"].as_str().unwrap());
    let second = json_get(&cloud, &cookie, &format!("{base}&after={after}")).await;
    let before = enc(second["prev"].as_str().unwrap());
    let back = json_get(&cloud, &cookie, &format!("{base}&before={before}")).await;
    assert_eq!(back["items"], first["items"]);
    for page in [&first, &second, &back] {
        assert_eq!(page["items"].as_array().unwrap().len(), 50);
        assert!(strings(page, "node_type").iter().all(|t| t == "Place"));
    }
}
both_clouds!(
    index_lists_pages_beyond_the_graph_cap,
    index_lists_pages_beyond_the_graph_cap_sqlite,
    index_lists_pages_beyond_the_graph_cap_pg
);
