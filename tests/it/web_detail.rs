use crate::common;

use std::collections::HashSet;
use std::sync::Arc;

use common::web::{get, login};
use common::{TestCloud, both_clouds};
use hippocampus::domain::{LangTag, NodeType, OriginalEntity, OriginalField, handle_key, utc_day};
use hippocampus::schemas::{
    ForgetRequest, ForgetResponse, MergePair, MergeRequest, MergeResponse, RememberInput,
    RememberOutcome,
};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::{LoggedChange, NewNode, NewOriginal};
use serde_json::{Value, json};
use uuid::Uuid;

const CANARY: &str = "zq-canary-7f3a";

async fn memory(cloud: &TestCloud) -> MemoryService {
    MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap()
}

async fn remember(memory: &MemoryService, value: Value) -> RememberOutcome {
    let input: RememberInput = serde_json::from_value(value).unwrap();
    memory.remember(input, "invented-cli").await.unwrap()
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

async fn json_get(cloud: &TestCloud, cookie: &str, path: &str) -> Value {
    let reply = get(cloud.addr, path, Some(cookie)).await;
    assert_eq!(reply.status, 200, "{path}: {}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    serde_json::from_slice(&reply.body).unwrap()
}

async fn status_of(cloud: &TestCloud, cookie: &str, path: &str) -> (u16, String) {
    let reply = get(cloud.addr, path, Some(cookie)).await;
    assert_eq!(reply.header("cache-control"), Some("no-store"), "{path}");
    (reply.status, reply.text())
}

async fn detail_requires_session(cloud: TestCloud) {
    for path in [
        "/api/nodes/AB!",
        "/api/nodes/abcdef/documents?bogus=1",
        "/api/nodes/abcdef/history?before=x",
        "/api/docs/abcdef",
    ] {
        let reply = get(cloud.addr, path, None).await;
        assert_eq!(reply.status, 401, "{path}");
        assert_eq!(reply.error().error, "unauthorized");
    }
    let cookie = login(&cloud).await;
    assert_eq!(status_of(&cloud, &cookie, "/api/nodes/abcdef").await.0, 404);
}
both_clouds!(
    detail_requires_session,
    detail_requires_session_sqlite,
    detail_requires_session_pg
);

async fn node_detail_full(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let out = remember(
        &memory,
        json!({
            "text": "Invented note about Alder, Bea and Ced.",
            "entities": [
                {"type": "Theme", "name": "Alder", "aliases": ["Alder tree"],
                 "summary": "Invented summary of Alder."},
                {"type": "Person", "name": "Bea"},
                {"type": "Person", "name": "Ced"}
            ],
            "links": [
                {"from": "Alder", "type": "related_to", "to": "Bea", "note": "first note"},
                {"from": "Ced", "type": "friend_of", "to": "Alder"}
            ]
        }),
    )
    .await;
    let (alder, bea, ced) = (
        &out.nodes[0].handle,
        &out.nodes[1].handle,
        &out.nodes[2].handle,
    );
    let cookie = login(&cloud).await;
    let node = json_get(&cloud, &cookie, &format!("/api/nodes/{}", key(alder))).await;
    assert_eq!(node["handle"], alder.as_str());
    assert_eq!(node["name"], "Alder");
    assert_eq!(node["node_type"], "Theme");
    assert_eq!(node["summary"], "Invented summary of Alder.");
    assert_eq!(node["aliases"], json!(["Alder tree"]));
    assert_eq!(node["redirected_from"], Value::Null);
    let links = node["links"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    let out_link = links.iter().find(|l| l["dir"] == "out").unwrap();
    assert_eq!(out_link["other_handle"], bea.as_str());
    assert_eq!(out_link["other_name"], "Bea");
    assert_eq!(out_link["other_type"], "Person");
    assert_eq!(out_link["edge_type"], "related_to");
    assert_eq!(out_link["note"], "first note");
    let in_link = links.iter().find(|l| l["dir"] == "in").unwrap();
    assert_eq!(in_link["other_handle"], ced.as_str());
    assert_eq!(in_link["edge_type"], "friend_of");
}
both_clouds!(
    node_detail_full,
    node_detail_full_sqlite,
    node_detail_full_pg
);

async fn loser_key_redirects(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let out = remember(
        &memory,
        json!({
            "text": "Invented note about two names for one grove.",
            "entities": [
                {"type": "Theme", "name": "Alder"},
                {"type": "Theme", "name": "Alder Grove"},
                {"type": "Person", "name": "Bea"}
            ],
            "links": [{"from": "Alder Grove", "type": "related_to", "to": "Bea"}]
        }),
    )
    .await;
    let pair = merge_pair(&memory, &out.nodes[0].handle, &out.nodes[1].handle).await;
    let (loser, survivor) = (handle_key(&pair.loser), handle_key(&pair.survivor));
    let cookie = login(&cloud).await;

    let via_loser = json_get(&cloud, &cookie, &format!("/api/nodes/{loser}")).await;
    let handle = via_loser["handle"].as_str().unwrap();
    assert!(survivor.starts_with(key(handle)), "{handle}");
    assert_eq!(via_loser["redirected_from"], format!("n:{loser}"));
    assert_eq!(via_loser["links"].as_array().unwrap().len(), 1);

    let via_survivor = json_get(&cloud, &cookie, &format!("/api/nodes/{survivor}")).await;
    assert_eq!(via_survivor["redirected_from"], Value::Null);
    assert_eq!(via_survivor["handle"], via_loser["handle"]);

    let hist_loser = json_get(&cloud, &cookie, &format!("/api/nodes/{loser}/history")).await;
    let hist_survivor = json_get(&cloud, &cookie, &format!("/api/nodes/{survivor}/history")).await;
    assert_eq!(hist_loser, hist_survivor);
    let items = hist_loser["items"].as_array().unwrap();
    let kinds: Vec<&str> = items.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"merged"), "{kinds:?}");
    assert!(kinds.contains(&"link_created"), "{kinds:?}");
    let merged = items.iter().find(|e| e["kind"] == "merged").unwrap();
    assert_eq!(merged["merged"], true);
}
both_clouds!(
    loser_key_redirects,
    loser_key_redirects_sqlite,
    loser_key_redirects_pg
);

async fn forgotten_is_410_without_content(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let out = remember(
        &memory,
        json!({
            "text": format!("Invented note {CANARY} about Alder and Bea."),
            "entities": [
                {"type": "Theme", "name": format!("Alder {CANARY}"),
                 "aliases": [format!("Elder {CANARY}")], "summary": format!("Summary {CANARY}")},
                {"type": "Person", "name": "Bea"}
            ],
            "links": [{"from": format!("Alder {CANARY}"), "type": "related_to", "to": "Bea",
                       "note": format!("Note {CANARY}")}]
        }),
    )
    .await;
    let (node, bea) = (out.nodes[0].handle.clone(), out.nodes[1].handle.clone());
    let doc = out.document.unwrap().handle;
    forget(&memory, &node).await;
    forget(&memory, &doc).await;
    let cookie = login(&cloud).await;
    let mut bodies = Vec::new();
    for path in [
        format!("/api/nodes/{}", key(&node)),
        format!("/api/nodes/{}/documents", key(&node)),
        format!("/api/nodes/{}/history", key(&node)),
        format!("/api/docs/{}", key(&doc)),
    ] {
        let (status, body) = status_of(&cloud, &cookie, &path).await;
        assert_eq!(
            (status, body.as_str()),
            (410, r#"{"error":"forgotten"}"#),
            "{path}"
        );
        bodies.push(body);
    }
    for path in [
        format!("/api/nodes/{}", key(&bea)),
        format!("/api/nodes/{}/history", key(&bea)),
        "/api/library/documents".to_owned(),
        "/api/library/nodes".to_owned(),
    ] {
        let (status, body) = status_of(&cloud, &cookie, &path).await;
        assert_eq!(status, 200, "{path}");
        bodies.push(body);
    }
    for body in bodies {
        assert!(!body.contains(CANARY), "{body}");
        assert!(!body.contains(key(&doc)), "{body}");
    }
}
both_clouds!(
    forgotten_is_410_without_content,
    forgotten_is_410_without_content_sqlite,
    forgotten_is_410_without_content_pg
);

async fn history_forgotten_document_link(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let out = remember(
        &memory,
        json!({
            "text": format!("Invented note {CANARY} about Alder."),
            "entities": [{"type": "Theme", "name": "Alder"}]
        }),
    )
    .await;
    let (node, doc) = (out.nodes[0].handle.clone(), out.document.unwrap().handle);
    let cookie = login(&cloud).await;
    let path = format!("/api/nodes/{}/history", key(&node));
    let before = json_get(&cloud, &cookie, &path).await;
    let linked = |page: &Value| {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == "document_linked")
            .cloned()
            .unwrap()
    };
    assert_eq!(linked(&before)["document"]["handle"], doc.as_str());

    forget(&memory, &doc).await;
    let (status, body) = status_of(&cloud, &cookie, &path).await;
    assert_eq!(status, 200);
    let after: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(linked(&after)["document"], Value::Null);
    assert!(
        !body.contains(CANARY) && !body.contains(key(&doc)),
        "{body}"
    );
}
both_clouds!(
    history_forgotten_document_link,
    history_forgotten_document_link_sqlite,
    history_forgotten_document_link_pg
);

const LINKED: usize = 55;

async fn node_documents_paged(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let mut node = String::new();
    for i in 0..LINKED {
        let out = remember(
            &memory,
            json!({
                "text": format!("Invented afternoon number {i:03} with Alder."),
                "occurred_at": format!("2026-01-{:02}", 1 + i % 28),
                "entities": [{"type": "Theme", "name": "Alder"}]
            }),
        )
        .await;
        node = out.nodes[0].handle.clone();
    }
    let loose = remember(
        &memory,
        json!({"text": "Invented unlinked evening.", "entities": [{"type": "Person", "name": "Bea"}]}),
    )
    .await
    .document
    .unwrap()
    .handle;
    let cookie = login(&cloud).await;
    let base = format!("/api/nodes/{}/documents", key(&node));
    let first = json_get(&cloud, &cookie, &base).await;
    assert_eq!(first["total"], LINKED);
    let (mut seen, mut path, mut sizes) = (HashSet::new(), base.clone(), Vec::new());
    loop {
        let page = json_get(&cloud, &cookie, &path).await;
        let items = page["items"].as_array().unwrap();
        sizes.push(items.len());
        for item in items {
            assert!(seen.insert(item["handle"].as_str().unwrap().to_owned()));
        }
        assert!(sizes.len() <= 4, "cursor walk does not terminate");
        match page["next"].as_str() {
            Some(next) => path = format!("{base}?after={}", enc(next)),
            None => break,
        }
    }
    assert_eq!(sizes, [50, 5]);
    assert_eq!(seen.len(), LINKED);
    assert!(!seen.contains(&loose));
}
both_clouds!(
    node_documents_paged,
    node_documents_paged_sqlite,
    node_documents_paged_pg
);

const ALIASES: usize = 55;

async fn history_paged(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let mut node = String::new();
    for i in 0..ALIASES {
        let out = remember(
            &memory,
            json!({
                "text": format!("Invented morning number {i:03} with Alder."),
                "entities": [{"type": "Theme", "name": "Alder", "aliases": [format!("Grove {i:03}")]}]
            }),
        )
        .await;
        node = out.nodes[0].handle.clone();
    }
    let cookie = login(&cloud).await;
    let base = format!("/api/nodes/{}/history", key(&node));
    let (mut path, mut sizes, mut stamps, mut aliases) = (base.clone(), Vec::new(), Vec::new(), 0);
    loop {
        let page = json_get(&cloud, &cookie, &path).await;
        let items = page["items"].as_array().unwrap();
        sizes.push(items.len());
        for item in items {
            stamps.push(item["at"].as_i64().unwrap());
            aliases += usize::from(item["kind"] == "alias_added");
        }
        assert!(sizes.len() <= 6, "cursor walk does not terminate");
        match page["next"].as_str() {
            Some(next) => path = format!("{base}?before={}", enc(next)),
            None => break,
        }
    }
    assert!(sizes.len() >= 2 && sizes[0] == 50, "{sizes:?}");
    assert_eq!(aliases, ALIASES);
    assert!(stamps.windows(2).all(|w| w[0] >= w[1]), "{stamps:?}");
}
both_clouds!(history_paged, history_paged_sqlite, history_paged_pg);

async fn document_reader(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let text = "Línea uno, invented.\nSegunda línea — ñandú\n日本語の一行";
    let out = remember(
        &memory,
        json!({
            "text": text, "lang": "es", "kind": "journal", "author": "user",
            "entities": [{"type": "Theme", "name": "Alder"}, {"type": "Person", "name": "Bea"}]
        }),
    )
    .await;
    let doc = out.document.unwrap().handle;
    let cookie = login(&cloud).await;
    let path = format!("/api/docs/{}", key(&doc));
    let plain = json_get(&cloud, &cookie, &path).await;
    assert_eq!(plain["handle"], doc.as_str());
    assert_eq!(plain["text"], text);
    assert_eq!(plain["lang"], "es");
    assert_eq!(plain["kind"], "journal");
    assert_eq!(plain["author"], "user");
    assert_eq!(plain["client"], "invented-cli");
    let names: Vec<&str> = plain["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Alder", "Bea"]);
    assert_eq!(plain["original"], Value::Null);
    assert_eq!(plain["occurred_at"], Value::Null);
    let stored = cloud.storage.documents_by_prefix(key(&doc)).await.unwrap()[0].id;
    let saved = cloud.storage.document(stored).await.unwrap().unwrap();
    assert_eq!(plain["saved_at"], saved.created_at);

    let dated = remember(
        &memory,
        json!({"text": "Invented dated note about Alder.", "occurred_at": "2019-05",
               "entities": [{"type": "Theme", "name": "Alder"}]}),
    )
    .await;
    let dated = dated.document.unwrap().handle;
    let detail = json_get(&cloud, &cookie, &format!("/api/docs/{}", key(&dated))).await;
    assert_eq!(detail["occurred_at"], "2019-05");
    assert!(detail["saved_at"].as_i64().unwrap() >= saved.created_at);

    let id = cloud.storage.documents_by_prefix(key(&doc)).await.unwrap()[0].id;
    let mut tx = cloud.storage.begin_write().await.unwrap();
    tx.insert_original(&NewOriginal {
        entity_id: id,
        entity: OriginalEntity::Document,
        field: OriginalField::Text,
        lang: LangTag::new("en").unwrap(),
        text: "First line, invented.".into(),
        at_ms: 1,
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let with = json_get(&cloud, &cookie, &path).await;
    assert_eq!(
        with["original"],
        json!({"lang": "en", "text": "First line, invented."})
    );
    assert_eq!(with["text"], text);
}
both_clouds!(document_reader, document_reader_sqlite, document_reader_pg);

async fn unknown_is_404(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    for path in [
        "/api/nodes/zzzzzz",
        "/api/nodes/zzzzzz/documents",
        "/api/nodes/zzzzzz/history",
        "/api/docs/zzzzzz",
    ] {
        let (status, body) = status_of(&cloud, &cookie, path).await;
        assert_eq!(
            (status, body.as_str()),
            (404, r#"{"error":"not_found"}"#),
            "{path}"
        );
    }
}
both_clouds!(unknown_is_404, unknown_is_404_sqlite, unknown_is_404_pg);

async fn bad_key_400(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    for path in [
        "/api/nodes/AB!",
        "/api/nodes/abc",
        "/api/nodes/abcdefabcdefabcdefabcdef",
        "/api/docs/AB!",
        "/api/nodes/zzzzzz/history?before=nope",
        "/api/nodes/zzzzzz/history?extra=1",
        "/api/nodes/zzzzzz/documents?after=nope",
    ] {
        let (status, body) = status_of(&cloud, &cookie, path).await;
        assert_eq!(
            (status, body.as_str()),
            (400, r#"{"error":"invalid"}"#),
            "{path}"
        );
    }
}
both_clouds!(bad_key_400, bad_key_400_sqlite, bad_key_400_pg);

async fn ambiguous_is_409(cloud: TestCloud) {
    let mut seen = std::collections::HashMap::new();
    let (a, b) = (0u128..)
        .find_map(|i| {
            let id = Uuid::from_u128(i);
            seen.insert(handle_key(&id)[..6].to_owned(), id)
                .map(|prev| (prev, id))
        })
        .unwrap();
    let mut tx = cloud.storage.begin_write().await.unwrap();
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
    tx.commit().await.unwrap();
    let cookie = login(&cloud).await;
    let short = &handle_key(&a)[..6];
    let (status, body) = status_of(&cloud, &cookie, &format!("/api/nodes/{short}")).await;
    assert_eq!((status, body.as_str()), (409, r#"{"error":"ambiguous"}"#));
    assert!(!body.contains("Alder") && !body.contains("Bea"));
    let full = json_get(&cloud, &cookie, &format!("/api/nodes/{}", handle_key(&a))).await;
    assert_eq!(full["name"], "Alder");
}
both_clouds!(
    ambiguous_is_409,
    ambiguous_is_409_sqlite,
    ambiguous_is_409_pg
);

async fn no_store_header(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let out = remember(
        &memory,
        json!({"text": "Invented quiet note.", "entities": [{"type": "Theme", "name": "Alder"}]}),
    )
    .await;
    let (node, doc) = (out.nodes[0].handle.clone(), out.document.unwrap().handle);
    let cookie = login(&cloud).await;
    for path in [
        format!("/api/nodes/{}", key(&node)),
        format!("/api/nodes/{}/documents", key(&node)),
        format!("/api/nodes/{}/history", key(&node)),
        format!("/api/docs/{}", key(&doc)),
        "/api/nodes/zzzzzz".to_owned(),
    ] {
        let reply = get(cloud.addr, &path, Some(&cookie)).await;
        assert_eq!(reply.header("cache-control"), Some("no-store"), "{path}");
    }
}
both_clouds!(no_store_header, no_store_header_sqlite, no_store_header_pg);

async fn node_documents_by_author(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let save = async |text: String, author: &str, name: &str| {
        remember(
            &memory,
            json!({"text": text, "author": author, "entities": [{"type": "Theme", "name": name}]}),
        )
        .await
    };
    let mut node = String::new();
    for i in 0..LINKED {
        let out = save(format!("Invented own note {i:03}."), "user", "Alder").await;
        node = out.nodes[0].handle.clone();
    }
    for i in 0..2 {
        save(format!("Invented agent note {i}."), "agent", "Alder").await;
    }
    let loose = save("Invented elsewhere.".to_owned(), "user", "Grove")
        .await
        .document
        .unwrap()
        .handle;
    let cookie = login(&cloud).await;
    let mut seen = HashSet::new();
    for (author, sizes) in [("user", vec![LINKED - 5, 5]), ("agent", vec![2])] {
        let base = format!("/api/nodes/{}/documents?author={author}", key(&node));
        let (mut path, mut walked) = (base.clone(), Vec::new());
        loop {
            let page = json_get(&cloud, &cookie, &path).await;
            assert_eq!(page["total"], sizes.iter().sum::<usize>(), "{author}");
            let items = page["items"].as_array().unwrap();
            walked.push(items.len());
            for item in items {
                assert_eq!(item["author"], author);
                assert!(seen.insert(item["handle"].as_str().unwrap().to_owned()));
            }
            assert!(
                walked.len() <= sizes.len(),
                "cursor walk does not terminate"
            );
            match page["next"].as_str() {
                Some(next) => path = format!("{base}&after={}", enc(next)),
                None => break,
            }
        }
        assert_eq!(walked, sizes, "{author}");
    }
    assert!(!seen.contains(&loose));
}
both_clouds!(
    node_documents_by_author,
    node_documents_by_author_sqlite,
    node_documents_by_author_pg
);

async fn set_thread(memory: &MemoryService, name: &str, status: &str) -> RememberOutcome {
    remember(
        memory,
        json!({
            "text": format!("Invented statement: {name} is {status}."),
            "author": "user",
            "entities": [{"type": "OpenThread", "name": name, "status": status}]
        }),
    )
    .await
}

async fn add_thread(memory: &MemoryService, name: &str) -> String {
    let out = remember(
        memory,
        json!({"text": format!("Invented task: {name}."),
               "entities": [{"type": "OpenThread", "name": name}]}),
    )
    .await;
    out.nodes[0].handle.clone()
}

fn thread_entries(page: &Value) -> Vec<&Value> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "closed" || e["kind"] == "reopened")
        .collect()
}

fn kinds<'a>(entries: &[&'a Value]) -> Vec<&'a str> {
    entries
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect()
}

async fn statements(cloud: &TestCloud, handle: &str) -> Vec<LoggedChange> {
    let id = cloud.storage.nodes_by_prefix(key(handle)).await.unwrap()[0].id;
    let mut found = cloud.storage.thread_statements(id).await.unwrap();
    found.sort_by_key(|c| c.record.hlc);
    found
}

async fn closed_on_only_for_a_closed_thread(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let thread = add_thread(&memory, "Call Bea").await;
    let open = add_thread(&memory, "Water the ferns").await;
    let theme = remember(
        &memory,
        json!({"text": "Invented theme.", "entities": [{"type": "Theme", "name": "Alder"}]}),
    )
    .await
    .nodes[0]
        .handle
        .clone();
    set_thread(&memory, "Call Bea", "closed").await;
    let cookie = login(&cloud).await;
    let path = format!("/api/nodes/{}", key(&thread));
    let record = &statements(&cloud, &thread).await[0].record;
    let node = json_get(&cloud, &cookie, &path).await;
    assert_eq!(node["closed_on"], utc_day(record.hlc.ms as i64));
    for other in [&open, &theme] {
        let node = json_get(&cloud, &cookie, &format!("/api/nodes/{}", key(other))).await;
        assert!(node.get("closed_on").is_none(), "{node}");
    }
    set_thread(&memory, "Call Bea", "open").await;
    let node = json_get(&cloud, &cookie, &path).await;
    assert!(node.get("closed_on").is_none(), "{node}");
}
both_clouds!(
    closed_on_only_for_a_closed_thread,
    closed_on_only_for_a_closed_thread_sqlite,
    closed_on_only_for_a_closed_thread_pg
);

async fn history_lists_closings_and_reopenings(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let thread = add_thread(&memory, "Call Bea").await;
    let cookie = login(&cloud).await;
    let path = format!("/api/nodes/{}/history", key(&thread));
    let before = json_get(&cloud, &cookie, &path).await;
    for status in ["closed", "open", "open", "closed"] {
        set_thread(&memory, "Call Bea", status).await;
    }
    let records = statements(&cloud, &thread).await;
    assert_eq!(records.len(), 4, "the confirmation is recorded");
    let after = json_get(&cloud, &cookie, &path).await;
    let entries = thread_entries(&after);
    assert_eq!(kinds(&entries), ["closed", "reopened", "closed"]);
    for (entry, c) in entries.iter().zip([&records[3], &records[1], &records[0]]) {
        assert_eq!(entry["at"], c.record.hlc.ms);
        assert_eq!(entry["device"], c.record.device_id.as_str());
        assert_eq!(entry["merged"], false);
    }
    let items = after["items"].as_array().unwrap();
    for entry in before["items"].as_array().unwrap() {
        assert!(items.contains(entry), "{entry}");
    }
}
both_clouds!(
    history_lists_closings_and_reopenings,
    history_lists_closings_and_reopenings_sqlite,
    history_lists_closings_and_reopenings_pg
);

async fn history_thread_events_across_merge(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let a = add_thread(&memory, "Call Bea").await;
    let b = add_thread(&memory, "Phone the invented Bea").await;
    let req = |confirm| MergeRequest {
        v: 1,
        a: a.clone(),
        b: b.clone(),
        confirm,
    };
    let MergeResponse::Preview(p) = memory.merge(req(None)).await.unwrap() else {
        panic!("expected preview");
    };
    let (survivor, loser) = (handle_key(&p.pair.survivor), handle_key(&p.pair.loser));
    let name_of = |id: &str| {
        if id.starts_with(key(&a)) {
            "Call Bea"
        } else {
            "Phone the invented Bea"
        }
    };
    set_thread(&memory, name_of(&loser), "closed").await;
    memory.merge(req(Some(p.pair))).await.unwrap();
    set_thread(&memory, name_of(&survivor), "open").await;
    let cookie = login(&cloud).await;
    let page = json_get(&cloud, &cookie, &format!("/api/nodes/{survivor}/history")).await;
    let entries = thread_entries(&page);
    assert_eq!(kinds(&entries), ["reopened", "closed"]);
    assert_eq!(entries[0]["merged"], false);
    assert_eq!(entries[1]["merged"], true);
}
both_clouds!(
    history_thread_events_across_merge,
    history_thread_events_across_merge_sqlite,
    history_thread_events_across_merge_pg
);

async fn history_reopening_across_pages(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let thread = add_thread(&memory, "Call Bea").await;
    set_thread(&memory, "Call Bea", "closed").await;
    for i in 0..ALIASES {
        remember(
            &memory,
            json!({"text": format!("Invented reminder {i:03}."),
                   "entities": [{"type": "OpenThread", "name": "Call Bea",
                                 "aliases": [format!("Ring {i:03}")]}]}),
        )
        .await;
    }
    set_thread(&memory, "Call Bea", "open").await;
    let cookie = login(&cloud).await;
    let base = format!("/api/nodes/{}/history", key(&thread));
    let (mut path, mut pages, mut seen) = (base.clone(), Vec::new(), HashSet::new());
    loop {
        let page = json_get(&cloud, &cookie, &path).await;
        for item in page["items"].as_array().unwrap() {
            assert!(seen.insert(item.to_string()), "{item}");
        }
        let next = page["next"].as_str().map(str::to_owned);
        pages.push(page);
        assert!(pages.len() <= 6, "cursor walk does not terminate");
        match next {
            Some(next) => path = format!("{base}?before={}", enc(&next)),
            None => break,
        }
    }
    assert_eq!(kinds(&thread_entries(&pages[0])), ["reopened"]);
    let older: Vec<&Value> = pages[1..].iter().flat_map(thread_entries).collect();
    assert_eq!(kinds(&older), ["closed"]);
}
both_clouds!(
    history_reopening_across_pages,
    history_reopening_across_pages_sqlite,
    history_reopening_across_pages_pg
);

async fn thread_merged_into_a_goal_shows_no_state(cloud: TestCloud) {
    let memory = memory(&cloud).await;
    let goal = remember(
        &memory,
        json!({"text": "Invented goal.", "entities": [{"type": "Goal", "name": "Keep in touch"}]}),
    )
    .await
    .nodes[0]
        .handle
        .clone();
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let thread = add_thread(&memory, "Call Bea").await;
    set_thread(&memory, "Call Bea", "closed").await;
    set_thread(&memory, "Call Bea", "open").await;
    set_thread(&memory, "Call Bea", "closed").await;
    let pair = merge_pair(&memory, &goal, &thread).await;
    assert!(handle_key(&pair.survivor).starts_with(key(&goal)));
    let cookie = login(&cloud).await;
    let base = format!("/api/nodes/{}", key(&goal));
    let node = json_get(&cloud, &cookie, &base).await;
    assert!(node.get("closed_on").is_none(), "{node}");
    let page = json_get(&cloud, &cookie, &format!("{base}/history")).await;
    assert!(thread_entries(&page).is_empty(), "{page}");
}
both_clouds!(
    thread_merged_into_a_goal_shows_no_state,
    thread_merged_into_a_goal_shows_no_state_sqlite,
    thread_merged_into_a_goal_shows_no_state_pg
);
