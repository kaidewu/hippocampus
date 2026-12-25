use crate::common;

use std::sync::Arc;

use common::engines::{Engine, PgEngine, SqliteEngine, StorageAll};
use common::web::{get, login, same_origin, web_request};
use common::{TestCloud, both_clouds};
use hippocampus::domain::{Author, DocKind, LangTag, NodeType, handle_key, text_hash};
use hippocampus::schemas::{
    ForgetRequest, ForgetResponse, MergeRequest, MergeResponse, RememberInput,
};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::{NewDocument, NewNode, PageAt};
use serde_json::{Value, json};
use sqlx::ConnectOptions;
use sqlx::sqlite::SqliteConnectOptions;
use uuid::Uuid;

const BASE_MS: i64 = 1_765_000_000_000;

fn key(handle: &str) -> &str {
    handle.split_once(':').unwrap().1
}

struct Page {
    id: Uuid,
    key: String,
}

async fn page(cloud: &TestCloud, node_type: NodeType, name: &str) -> Page {
    let id = Uuid::now_v7();
    let mut tx = cloud.storage.begin_write().await.unwrap();
    tx.insert_node(&NewNode {
        id,
        handle_key: handle_key(&id),
        node_type,
        name: name.into(),
        name_norm: name.to_lowercase(),
        summary: None,
        at_ms: BASE_MS,
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();
    Page {
        id,
        key: handle_key(&id),
    }
}

/// A theme page and one document dated 2025-05-05, both through `remember`: (page, document).
async fn remembered(memory: &MemoryService, text: &str, name: &str) -> (String, String) {
    let input: RememberInput = serde_json::from_value(json!({
        "text": text, "occurred_at": "2025-05-05",
        "entities": [{"type": "Theme", "name": name}]
    }))
    .unwrap();
    let out = memory.remember(input, "invented-cli").await.unwrap();
    (out.nodes[0].handle.clone(), out.document.unwrap().handle)
}

/// Writes through storage, so dates that `remember` would reject can be seeded.
async fn doc(
    cloud: &TestCloud,
    title: &str,
    occurred: Option<&str>,
    at_ms: i64,
    pages: &[&Page],
) -> Uuid {
    let id = Uuid::now_v7();
    let mut tx = cloud.storage.begin_write().await.unwrap();
    tx.insert_document(&NewDocument {
        id,
        handle_key: handle_key(&id),
        kind: DocKind::Journal,
        author: Author::User,
        client: "invented-cli".into(),
        lang: LangTag::new("en").unwrap(),
        text_hash: text_hash(title),
        text: title.into(),
        occurred_at: occurred.map(str::to_owned),
        at_ms,
    })
    .await
    .unwrap();
    for p in pages {
        tx.link_node_document(p.id, id, at_ms).await.unwrap();
    }
    tx.commit().await.unwrap();
    id
}

async fn json_get(cloud: &TestCloud, cookie: &str, path: &str) -> Value {
    let reply = get(cloud.addr, path, Some(cookie)).await;
    assert_eq!(reply.status, 200, "{path}: {}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    serde_json::from_slice(&reply.body).unwrap()
}

async fn status(cloud: &TestCloud, cookie: Option<&str>, path: &str) -> u16 {
    let reply = get(cloud.addr, path, cookie).await;
    assert_eq!(reply.header("cache-control"), Some("no-store"), "{path}");
    reply.status
}

async fn periods(cloud: &TestCloud, cookie: &str, query: &str) -> Vec<(String, u64)> {
    let path = format!("/api/timeline/periods?{query}");
    json_get(cloud, cookie, &path).await["periods"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["period"].as_str().unwrap().to_owned(),
                p["total"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn previews(page: &Value) -> Vec<String> {
    page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["preview"].as_str().unwrap().to_owned())
        .collect()
}

async fn memories(cloud: &TestCloud, cookie: &str, query: &str) -> Value {
    json_get(cloud, cookie, &format!("/api/timeline/memories?{query}")).await
}

fn counts(list: &[(&str, u64)]) -> Vec<(String, u64)> {
    list.iter().map(|(p, n)| ((*p).to_owned(), *n)).collect()
}

async fn session_and_parameters(cloud: TestCloud) {
    let routes = [
        "/api/timeline/periods",
        "/api/timeline/memories?period=undated",
        "/api/timeline/choices",
    ];
    for path in routes {
        for cookie in [None, Some("hippocampus_session=unknown")] {
            assert_eq!(status(&cloud, cookie, path).await, 401, "{path}");
        }
    }
    assert_eq!(
        status(&cloud, None, "/api/timeline/memories?period=x").await,
        401
    );
    let cookie = login(&cloud).await;
    let id = Uuid::now_v7().simple().to_string();
    let plain = format!("5.{id}");
    let dated = format!("5.{id}.2025-03-01");
    for bad in [
        "periods?year=25",
        "periods?year=20256",
        "periods?year=abcd",
        "periods?extra=1",
        "periods?node=AB!",
        "periods?person=",
        "memories",
        "memories?period=2025-00",
        "memories?period=2025-13",
        "memories?period=2025-3",
        "memories?period=2025-03-01",
        "memories?period=march",
        "memories?period=undated&year=2025",
        "memories?period=2025-03&after=nope",
        "memories?period=undated&before=nope",
        &format!("memories?period=2025-03&after={plain}"),
        &format!("memories?period=undated&after={dated}"),
        "choices?person=abcdef",
        "choices?node=AB!",
    ] {
        let path = format!("/api/timeline/{bad}");
        assert_eq!(status(&cloud, Some(&cookie), &path).await, 400, "{path}");
    }
    for good in [
        format!("memories?period=2025-03&after={dated}"),
        format!("memories?period=undated&before={plain}"),
    ] {
        let path = format!("/api/timeline/{good}");
        assert_eq!(status(&cloud, Some(&cookie), &path).await, 200, "{path}");
    }
    assert_eq!(
        status(&cloud, Some(&cookie), "/api/timeline/periods?node=zzzzzz").await,
        404
    );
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
    assert!(out.status < 300, "{}", out.status);
    for path in routes {
        assert_eq!(status(&cloud, Some(&cookie), path).await, 401, "{path}");
    }
}
both_clouds!(
    session_and_parameters,
    session_and_parameters_sqlite,
    session_and_parameters_pg
);

async fn every_memory_has_one_period(cloud: TestCloud) {
    let dates = [
        Some("2025"),
        Some("2025-03"),
        Some("2025-03-01"),
        Some("2025-03-31"),
        Some("2025-04-01"),
        Some("2025-12-31"),
        Some("2026-01-01"),
        None,
        Some("2025-13-01"),
    ];
    for (i, date) in dates.iter().enumerate() {
        doc(
            &cloud,
            &format!("memory {i}"),
            *date,
            BASE_MS + i as i64,
            &[],
        )
        .await;
    }
    let cookie = login(&cloud).await;
    let years = periods(&cloud, &cookie, "").await;
    assert_eq!(
        years,
        counts(&[("2026", 1), ("2025", 6), ("undated", 2)]),
        "{years:?}"
    );
    assert_eq!(
        periods(&cloud, &cookie, "year=2025").await,
        counts(&[("2025-12", 1), ("2025-04", 1), ("2025-03", 3), ("2025", 1)])
    );
    assert_eq!(
        periods(&cloud, &cookie, "year=2026").await,
        counts(&[("2026-01", 1)])
    );

    let mut seen = Vec::new();
    for period in [
        "2026-01", "2025-12", "2025-04", "2025-03", "2025", "undated",
    ] {
        let page = memories(&cloud, &cookie, &format!("period={period}")).await;
        assert_eq!(page["total"], previews(&page).len(), "{period}");
        seen.extend(previews(&page));
    }
    seen.sort();
    let all: Vec<String> = (0..dates.len()).map(|i| format!("memory {i}")).collect();
    assert_eq!(seen, all);

    let march = memories(&cloud, &cookie, "period=2025-03").await;
    assert_eq!(previews(&march), ["memory 3", "memory 2", "memory 1"]);
    assert_eq!(march["items"][2]["occurred_at"], "2025-03");
    let bare = memories(&cloud, &cookie, "period=2025").await;
    assert_eq!(previews(&bare), ["memory 0"]);
    let undated = memories(&cloud, &cookie, "period=undated").await;
    assert_eq!(previews(&undated), ["memory 8", "memory 7"]);
    assert_eq!(undated["items"][0]["occurred_at"], "2025-13-01");
    assert_eq!(undated["items"][1]["occurred_at"], Value::Null);
    let item = &march["items"][0];
    assert_eq!(item["saved_at"], BASE_MS + 3);
    assert_eq!(item["kind"], "journal");
    assert_eq!(item["author"], "user");
    assert_eq!(item["client"], "invented-cli");
    assert_eq!(item["lang"], "en");
    assert!(item["handle"].as_str().unwrap().starts_with("d:"));
    assert!(item.get("date").is_none(), "{item}");
}
both_clouds!(
    every_memory_has_one_period,
    every_memory_has_one_period_sqlite,
    every_memory_has_one_period_pg
);

async fn late_recording_and_undated(cloud: TestCloud) {
    let now = 1_798_000_000_000;
    doc(&cloud, "late", Some("2019-05-02"), now, &[]).await;
    doc(&cloud, "unknown", None, now, &[]).await;
    let cookie = login(&cloud).await;
    assert_eq!(
        periods(&cloud, &cookie, "").await,
        counts(&[("2019", 1), ("undated", 1)])
    );
    let late = memories(&cloud, &cookie, "period=2019-05").await;
    assert_eq!(late["items"][0]["occurred_at"], "2019-05-02");
    assert_eq!(late["items"][0]["saved_at"], now);
    let undated = memories(&cloud, &cookie, "period=undated").await;
    assert_eq!(previews(&undated), ["unknown"]);
    assert_eq!(undated["items"][0]["occurred_at"], Value::Null);
}
both_clouds!(
    late_recording_and_undated,
    late_recording_and_undated_sqlite,
    late_recording_and_undated_pg
);

async fn walk(cloud: &TestCloud, cookie: &str, period: &str) {
    let base = format!("period={period}");
    let mut current = memories(cloud, cookie, &base).await;
    let (mut forward, mut pages) = (previews(&current), vec![previews(&current)]);
    let mut added = false;
    while let Some(next) = current["next"].as_str().map(str::to_owned) {
        current = memories(cloud, cookie, &format!("{base}&after={next}")).await;
        assert_eq!(current["total"], if added { 121 } else { 120 });
        forward.extend(previews(&current));
        pages.push(previews(&current));
        if !added {
            let date = (period != "undated").then_some("2024-02-02");
            doc(cloud, &format!("{period} newest"), date, BASE_MS + 999, &[]).await;
            added = true;
        }
        assert!(pages.len() < 6, "{period}: paging does not end");
    }
    let mut unique = forward.clone();
    unique.sort();
    unique.dedup();
    assert_eq!((forward.len(), unique.len()), (120, 120), "{period}");

    let mut index = pages.len() - 1;
    while index > 0 {
        let prev = current["prev"].as_str().unwrap().to_owned();
        current = memories(cloud, cookie, &format!("{base}&before={prev}")).await;
        index -= 1;
        assert_eq!(current["total"], 121);
        if index > 0 {
            assert_eq!(previews(&current), pages[index], "{period} page {index}");
        }
    }
}

async fn equal_dates_page_without_gaps(cloud: TestCloud) {
    for i in 0..120 {
        let title = format!("dated {i}");
        doc(&cloud, &title, Some("2024-02-02"), BASE_MS, &[]).await;
        doc(&cloud, &format!("undated {i}"), None, BASE_MS, &[]).await;
    }
    let cookie = login(&cloud).await;
    walk(&cloud, &cookie, "2024-02").await;
    walk(&cloud, &cookie, "undated").await;
}
both_clouds!(
    equal_dates_page_without_gaps,
    equal_dates_page_without_gaps_sqlite,
    equal_dates_page_without_gaps_pg
);

async fn scope_needs_every_page(cloud: TestCloud) {
    let article = page(&cloud, NodeType::Goal, "Alder").await;
    let person = page(&cloud, NodeType::Person, "Bea").await;
    let place = page(&cloud, NodeType::Place, "Cedar").await;
    let theme = page(&cloud, NodeType::Theme, "Dune").await;
    let unused = page(&cloud, NodeType::Emotion, "Elm").await;
    let date = Some("2025-05-05");
    doc(&cloud, "article only", date, BASE_MS, &[&article]).await;
    doc(
        &cloud,
        "article and person",
        date,
        BASE_MS + 1,
        &[&article, &person],
    )
    .await;
    doc(
        &cloud,
        "person and place",
        date,
        BASE_MS + 2,
        &[&person, &place],
    )
    .await;
    doc(&cloud, "place", None, BASE_MS + 3, &[&place]).await;
    let removed = doc(&cloud, "removed link", date, BASE_MS + 4, &[&theme]).await;
    let mut tx = cloud.storage.begin_write().await.unwrap();
    tx.link_node_document(unused.id, removed, BASE_MS)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let cookie = login(&cloud).await;

    let month = async |query: String| {
        previews(&memories(&cloud, &cookie, &format!("period=2025-05&{query}")).await)
    };
    let (a, p, c) = (&article.key, &person.key, &place.key);
    assert_eq!(
        month(format!("node={a}")).await,
        ["article and person", "article only"]
    );
    assert_eq!(
        month(format!("node={a}&person={p}")).await,
        ["article and person"]
    );
    assert_eq!(
        month(format!("person={p}&place={c}")).await,
        ["person and place"]
    );
    assert_eq!(
        month(format!("node={p}&person={p}")).await,
        ["person and place", "article and person"]
    );
    assert_eq!(
        month(format!("node={a}&place={c}")).await,
        Vec::<String>::new()
    );
    assert_eq!(
        periods(&cloud, &cookie, &format!("node={a}&person={p}")).await,
        counts(&[("2025", 1)])
    );
    assert_eq!(
        periods(&cloud, &cookie, &format!("year=2025&place={c}")).await,
        counts(&[("2025-05", 1)])
    );
    assert_eq!(
        periods(&cloud, &cookie, &format!("place={c}")).await,
        counts(&[("2025", 1), ("undated", 1)])
    );

    let names = async |query: &str| -> Vec<String> {
        json_get(&cloud, &cookie, &format!("/api/timeline/choices{query}")).await["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(names("").await, ["Bea", "Cedar", "Dune", "Elm"]);
    assert_eq!(names(&format!("?node={a}")).await, ["Bea"]);
}
both_clouds!(
    scope_needs_every_page,
    scope_needs_every_page_sqlite,
    scope_needs_every_page_pg
);

async fn removed_links_do_not_count(cloud: TestCloud) {
    let theme = page(&cloud, NodeType::Theme, "Dune").await;
    let gone = doc(&cloud, "unlinked", Some("2025-05-05"), BASE_MS, &[&theme]).await;
    let cookie = login(&cloud).await;
    let memory = MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let handle = json_get(&cloud, &cookie, "/api/timeline/choices").await["pages"][0]["handle"]
        .as_str()
        .unwrap()
        .to_owned();
    let request = |confirm| ForgetRequest {
        v: 1,
        handle: handle.clone(),
        with_documents: false,
        confirm,
    };
    let ForgetResponse::Preview(p) = memory.forget(request(None)).await.unwrap() else {
        panic!("expected preview");
    };
    memory.forget(request(Some(p.target_id))).await.unwrap();

    let forgotten = format!("/api/timeline/periods?node={}", theme.key);
    assert_eq!(status(&cloud, Some(&cookie), &forgotten).await, 410);
    assert_eq!(
        periods(&cloud, &cookie, "").await,
        counts(&[("2025", 1)]),
        "the document itself stays"
    );
    assert!(
        !cloud
            .storage
            .document_nodes(gone)
            .await
            .unwrap()
            .iter()
            .any(|n| n.id == theme.id)
    );
    let choices = json_get(&cloud, &cookie, "/api/timeline/choices").await;
    assert_eq!(choices["pages"], Value::Array(Vec::new()));
}
both_clouds!(
    removed_links_do_not_count,
    removed_links_do_not_count_sqlite,
    removed_links_do_not_count_pg
);

async fn merged_and_forgotten(cloud: TestCloud) {
    let memory = MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let survivor = remembered(&memory, "of survivor", "Alder").await;
    let loser = remembered(&memory, "of loser", "Alder tree").await;
    let doomed = loser.1;
    let merge = |confirm| MergeRequest {
        v: 1,
        a: survivor.0.clone(),
        b: loser.0.clone(),
        confirm,
    };
    let MergeResponse::Preview(p) = memory.merge(merge(None)).await.unwrap() else {
        panic!("expected preview");
    };
    memory.merge(merge(Some(p.pair))).await.unwrap();
    let cookie = login(&cloud).await;
    for k in [key(&survivor.0), key(&loser.0)] {
        assert_eq!(
            periods(&cloud, &cookie, &format!("node={k}")).await,
            counts(&[("2025", 2)])
        );
    }

    let handle = doomed;
    let request = |confirm| ForgetRequest {
        v: 1,
        handle: handle.clone(),
        with_documents: false,
        confirm,
    };
    let ForgetResponse::Preview(p) = memory.forget(request(None)).await.unwrap() else {
        panic!("expected preview");
    };
    memory.forget(request(Some(p.target_id))).await.unwrap();
    assert_eq!(periods(&cloud, &cookie, "").await, counts(&[("2025", 1)]));
    let month = memories(&cloud, &cookie, "period=2025-05").await;
    assert_eq!(previews(&month), ["of survivor"]);
    assert_eq!(month["total"], 1);
    let choices = json_get(&cloud, &cookie, "/api/timeline/choices").await;
    assert_eq!(choices["pages"].as_array().unwrap().len(), 1);
}
both_clouds!(
    merged_and_forgotten,
    merged_and_forgotten_sqlite,
    merged_and_forgotten_pg
);

/// No write path soft-deletes a link today, so the guard is checked with raw SQL.
async fn soft_deleted_link(store: Arc<dyn StorageAll>, unlink: impl AsyncFnOnce()) {
    let (theme, id) = (Uuid::now_v7(), Uuid::now_v7());
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&NewNode {
        id: theme,
        handle_key: handle_key(&theme),
        node_type: NodeType::Theme,
        name: "Dune".into(),
        name_norm: "dune".into(),
        summary: None,
        at_ms: BASE_MS,
    })
    .await
    .unwrap();
    tx.insert_document(&NewDocument {
        id,
        handle_key: handle_key(&id),
        kind: DocKind::Journal,
        author: Author::User,
        client: "invented-cli".into(),
        lang: LangTag::new("en").unwrap(),
        text_hash: text_hash("unlinked"),
        text: "unlinked".into(),
        occurred_at: Some("2025-05-05".into()),
        at_ms: BASE_MS,
    })
    .await
    .unwrap();
    tx.link_node_document(theme, id, BASE_MS).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(store.timeline_choices(None).await.unwrap().len(), 1);

    unlink().await;
    assert!(
        store
            .timeline_periods(None, &[theme])
            .await
            .unwrap()
            .is_empty()
    );
    let rows = store
        .timeline_memories("2025-05", &[theme], &PageAt::First, 10)
        .await
        .unwrap();
    assert_eq!((rows.rows.len(), rows.total), (0, 0));
    assert!(store.timeline_choices(None).await.unwrap().is_empty());
}

const UNLINK: &str = "UPDATE node_documents SET deleted_at = 1";

#[tokio::test]
async fn soft_deleted_link_sqlite() {
    let engine = SqliteEngine(tempfile::tempdir().unwrap());
    let store = engine.open_cloud().await;
    let path = engine.0.path().join("cloud.db");
    soft_deleted_link(store, async || {
        let options = SqliteConnectOptions::new().filename(path);
        let mut raw = options.connect().await.unwrap();
        sqlx::query(UNLINK).execute(&mut raw).await.unwrap();
    })
    .await;
}

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn soft_deleted_link_pg() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let store = engine.open_cloud().await;
    soft_deleted_link(store, async || {
        let mut raw = engine.options().connect().await.unwrap();
        sqlx::query(UNLINK).execute(&mut raw).await.unwrap();
    })
    .await;
}
