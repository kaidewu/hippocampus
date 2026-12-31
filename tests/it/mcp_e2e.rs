use crate::common;

use std::time::Duration;

use common::{call, mcp_client, spawn_service, text_of};
use hippocampus::mcp::instructions::INSTRUCTIONS;
use rmcp::model::CallToolRequestParams;
use serde_json::json;
use tempfile::TempDir;

fn handle_after(line: &str, marker: &str) -> String {
    let part = line
        .split(" · ")
        .find_map(|p| p.strip_prefix(marker))
        .unwrap();
    part.split_whitespace().next().unwrap().to_owned()
}

#[tokio::test]
async fn tools_list_is_the_five_tools() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    let mut names: Vec<String> = client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["brief", "read", "recall", "remember", "update_persona"]
    );
    assert_eq!(
        client
            .peer_info()
            .unwrap()
            .server_info
            .as_ref()
            .unwrap()
            .name,
        "hippocampus"
    );
}

#[tokio::test]
async fn remember_then_read_round_trip() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "round-trip").await;
    let text = "Ana Ruiz and I walked along the river this morning.";
    let line = text_of(
        &call(
            &client,
            "remember",
            json!({"text": text, "entities": [{"type": "Person", "name": "Ana Ruiz", "summary": "Close friend."}]}),
        )
        .await,
    );
    assert!(line.starts_with("ok · doc d:"), "{line}");
    let node = handle_after(&line, "nodes ");
    let doc = handle_after(&line, "doc ");

    let card = call(&client, "read", json!({"handle": node})).await;
    assert_eq!(card.is_error, Some(false));
    assert!(text_of(&card).contains("Ana Ruiz [Person]"));
    assert!(text_of(&card).contains("summary: Close friend."));

    let page = text_of(&call(&client, "read", json!({"handle": doc})).await);
    assert!(page.contains("client round-trip"), "{page}");
    assert!(page.ends_with(text), "{page}");
}

#[tokio::test]
async fn errors_are_is_error_results() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    let result = call(
        &client,
        "remember",
        json!({"text": "A day out.", "entities": [{"type": "Persn", "name": "Bea Soto"}]}),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
    let text = text_of(&result);
    assert!(text.starts_with("error: invalid input (1 issue)"), "{text}");
    assert!(text.contains("entities[0].type: unknown_type"), "{text}");
}

#[tokio::test]
async fn closing_a_thread_marks_its_card() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    let thread =
        json!({"type": "OpenThread", "name": "Fix the invented shed roof", "status": "closed"});
    let early = call(
        &client,
        "remember",
        json!({"text": "It is fixed.", "author": "user", "entities": [thread]}),
    )
    .await;
    assert_eq!(early.is_error, Some(true));
    assert!(text_of(&early).contains("entities[0].status: unknown_thread"));

    let line = text_of(
        &call(
            &client,
            "remember",
            json!({"text": "The roof leaks.", "entities": [{"type": "OpenThread", "name": "Fix the invented shed roof"}]}),
        )
        .await,
    );
    let node = handle_after(&line, "nodes ");
    let closed = call(
        &client,
        "remember",
        json!({"text": "It is fixed.", "author": "user", "entities": [thread]}),
    )
    .await;
    assert_eq!(closed.is_error, Some(false), "{}", text_of(&closed));
    let card = text_of(&call(&client, "read", json!({"handle": node})).await);
    let first = card.lines().next().unwrap();
    assert!(first.contains("[OpenThread] closed "), "{card}");

    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 5);
    let remember = tools.iter().find(|t| t.name == "remember").unwrap();
    let desc = remember.description.as_deref().unwrap();
    assert!(desc.contains("Only the user's own statement closes a thread"));
}

#[tokio::test]
async fn closed_thread_leaves_brief_is_marked_in_recall_and_returns() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "threads").await;
    let long = |word: &str| format!("{word} {}", "filler ".repeat(55));
    let thread = json!({"type": "OpenThread", "name": "Fix the invented shed roof", "summary": long("kilnmarker")});
    let mut entities = vec![
        thread,
        json!({"type": "OpenThread", "name": "Call the invented choir"}),
    ];
    for i in 0..5 {
        entities.push(json!({"type": "Theme", "name": format!("Kilnmarker topic {i}"), "summary": long("kilnmarker kilnmarker")}));
    }
    let text = "Two things are pending.";
    let made = call(
        &client,
        "remember",
        json!({"text": text, "entities": entities}),
    )
    .await;
    assert_eq!(made.is_error, Some(false), "{}", text_of(&made));
    let brief = text_of(&call(&client, "brief", json!({})).await);
    assert!(brief.contains("## open threads (2)"), "{brief}");
    assert!(brief.contains("Fix the invented shed roof"), "{brief}");

    let state = |status: &str, text: &str| {
        json!({"text": text, "author": "user", "entities": [
            {"type": "OpenThread", "name": "Fix the invented shed roof", "status": status}
        ]})
    };
    let closed = call(&client, "remember", state("closed", "The roof is fixed.")).await;
    assert_eq!(closed.is_error, Some(false), "{}", text_of(&closed));
    let brief = text_of(&call(&client, "brief", json!({})).await);
    assert!(brief.contains("## open threads (1)"), "{brief}");
    assert!(!brief.contains("Fix the invented shed roof"), "{brief}");

    let by_name = json!({"query": "Fix the invented shed roof"});
    let detail = text_of(&call(&client, "recall", by_name.clone()).await);
    let line = |out: &str| {
        out.lines()
            .find(|l| l.contains("Fix the invented shed roof [OpenThread]"))
            .map(str::to_owned)
            .expect(out)
    };
    assert!(line(&detail).contains("[OpenThread] closed "), "{detail}");
    let broad = text_of(
        &call(
            &client,
            "recall",
            json!({"query": "kilnmarker", "max_chars": 2000}),
        )
        .await,
    );
    let (_, more) = broad.split_once("## more\n").expect(&broad);
    assert!(line(more).contains("[OpenThread] closed "), "{broad}");

    let reopened = call(&client, "remember", state("open", "The roof leaks again.")).await;
    assert_eq!(reopened.is_error, Some(false), "{}", text_of(&reopened));
    let brief = text_of(&call(&client, "brief", json!({})).await);
    assert!(brief.contains("## open threads (2)"), "{brief}");
    assert!(brief.contains("Fix the invented shed roof"), "{brief}");
    let detail = text_of(&call(&client, "recall", by_name).await);
    assert!(!line(&detail).contains("closed"), "{detail}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_clients_share_one_new_entity() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let addr = svc.addr;
    let tasks: Vec<_> = (0..8)
        .map(|i| {
            tokio::spawn(async move {
                let name = format!("c{i}");
                let client = mcp_client(addr, &name).await;
                let text = format!("Session {i} went out with Zed Example today.");
                let remember = call(
                    &client,
                    "remember",
                    json!({"text": text, "entities": [{"type": "Person", "name": "Zed Example"}]}),
                )
                .await;
                assert_eq!(remember.is_error, Some(false));
                let line = text_of(&remember);
                let doc = handle_after(&line, "doc ");
                let page = text_of(&call(&client, "read", json!({"handle": doc})).await);
                assert!(page.contains(&format!("client {name}")), "{page}");
                (line, doc)
            })
        })
        .collect();
    let mut lines = Vec::new();
    let mut docs = std::collections::HashSet::new();
    for task in tasks {
        let (line, doc) = task.await.unwrap();
        lines.push(line);
        docs.insert(doc);
    }
    assert_eq!(docs.len(), 8);
    let node_handles: std::collections::HashSet<_> =
        lines.iter().map(|l| handle_after(l, "nodes ")).collect();
    assert_eq!(node_handles.len(), 1, "{lines:?}");
    let new_count = lines
        .iter()
        .filter(|l| l.contains("Zed Example [Person] new"))
        .count();
    assert_eq!(new_count, 1, "{lines:?}");
}

#[tokio::test]
async fn shutdown_returns_within_five_seconds_with_open_session() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let _client = mcp_client(svc.addr, "alpha").await;
    svc.shutdown.cancel();
    let result = tokio::time::timeout(Duration::from_secs(5), svc.join).await;
    assert!(result.is_ok(), "serve did not stop within 5 s");
}

#[cfg(unix)]
#[tokio::test]
async fn database_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    call(&client, "remember", json!({"text": "A quiet note."})).await;
    let mode = std::fs::metadata(dir.path().join("h.db"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

fn filler(chars: usize) -> String {
    "The quiet river walk went on. ".repeat(chars / 30 + 1)[..chars].to_owned()
}

#[tokio::test]
async fn remember_then_recall_shows_handle_and_semantic_off() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "recaller").await;
    let line = text_of(
        &call(
            &client,
            "remember",
            json!({"text": "Pottery class with Ana Ruiz.", "entities": [
                {"type": "Theme", "name": "Pottery", "aliases": ["ceramica"], "summary": "Weekend hobby."}]}),
        )
        .await,
    );
    let node = handle_after(&line, "nodes ");
    let result = call(
        &client,
        "recall",
        json!({"query": "ceramica", "max_chars": 2500}),
    )
    .await;
    assert_eq!(result.is_error, Some(false));
    let out = text_of(&result);
    assert!(out.starts_with("# recall · "), "{out}");
    assert!(
        out.lines().next().unwrap().ends_with("semantic:off"),
        "{out}"
    );
    assert!(
        out.contains(&format!("{node} Pottery [Theme] aka ceramica")),
        "{out}"
    );
    assert!(out.chars().count() <= 2500);
}

#[tokio::test]
async fn long_document_excerpt_continues_with_read() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "long").await;
    let text = format!("{} kilnmarker {}", filler(22_000), filler(23_000));
    let remembered = call(&client, "remember", json!({"text": text})).await;
    assert_eq!(remembered.is_error, Some(false), "{}", text_of(&remembered));
    let out = text_of(&call(&client, "recall", json!({"query": "kilnmarker"})).await);
    let marker = out
        .lines()
        .find(|l| l.starts_with("→ more: read d:"))
        .expect(&out);
    let mut parts = marker.trim_start_matches("→ more: read ").split(" offset ");
    let handle = parts.next().unwrap();
    let offset: u32 = parts.next().unwrap().parse().unwrap();
    let page = call(&client, "read", json!({"handle": handle, "offset": offset})).await;
    assert_eq!(page.is_error, Some(false), "{}", text_of(&page));
}

#[tokio::test]
async fn omitted_lists_only_relevant_items() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "omit").await;
    for i in 0..12 {
        let text = format!("Entry {i}. {} kilnmarker {}", filler(1_500), filler(1_500));
        call(&client, "remember", json!({"text": text})).await;
    }
    let unrelated = text_of(
        &call(
            &client,
            "remember",
            json!({"text": "Nothing about the topic here."}),
        )
        .await,
    );
    let unrelated = handle_after(&unrelated, "doc ");
    let out = text_of(
        &call(
            &client,
            "recall",
            json!({"query": "kilnmarker", "max_chars": 2000}),
        )
        .await,
    );
    assert!(out.chars().count() <= 2000, "{}", out.chars().count());
    let omitted = out
        .lines()
        .find(|l| l.starts_with("## omitted"))
        .expect(&out);
    assert!(omitted.contains("d:"), "{omitted}");
    assert!(!out.contains(&unrelated), "{out}");
}

#[tokio::test]
async fn recall_errors_are_is_error_results() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "bad").await;
    let result = call(
        &client,
        "recall",
        json!({"query": "x", "focus": ["d:abcdef"]}),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text_of(&result).contains("focus[0]: invalid_handle"),
        "{}",
        text_of(&result)
    );
}

#[tokio::test]
async fn instructions_and_descriptions_fit_claude_code() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    call(
        &client,
        "remember",
        json!({"text": "Walked with Ana Ruiz.", "entities": [{"type": "Person", "name": "Ana Ruiz"}]}),
    )
    .await;
    let served = client.peer_info().unwrap().instructions.clone();
    assert_eq!(served.as_deref(), Some(INSTRUCTIONS));
    assert_eq!(INSTRUCTIONS.chars().count(), 1_820);
    assert!(INSTRUCTIONS.chars().count() < 2_048);
    let tools = client.list_all_tools().await.unwrap();
    for tool in &tools {
        let desc = tool.description.as_ref().expect("description");
        assert!(desc.chars().count() < 4_096, "{}", tool.name);
    }
    let brief = tools.iter().find(|t| t.name == "brief").unwrap();
    let brief = brief.description.as_deref().unwrap();
    for rule in [
        "Open threads are context",
        "relates to the conversation",
        "one follow-up question per session",
        "60 days",
        "review them all",
        "on that thread",
        "`status`",
        "still open",
    ] {
        assert!(INSTRUCTIONS.contains(rule), "{rule}");
        assert!(brief.contains(rule), "{rule}");
    }
}

#[tokio::test]
async fn brief_accepts_no_arguments_and_empty_object() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    let bare = client
        .call_tool(CallToolRequestParams::new("brief"))
        .await
        .unwrap();
    assert_eq!(bare.is_error, Some(false));
    let empty = call(&client, "brief", json!({})).await;
    assert_eq!(empty.is_error, Some(false));
    assert_eq!(text_of(&bare), text_of(&empty));
}

#[tokio::test]
async fn long_node_card_is_read_to_its_last_page() {
    tokio::time::timeout(Duration::from_secs(30), follow_long_node_card())
        .await
        .expect("paging did not finish");
}

async fn follow_long_node_card() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "pager").await;
    let mut entities = vec![json!({"type": "Theme", "name": "Invented Hub"})];
    let mut links = Vec::new();
    for i in 0..49 {
        let name = format!("Invented Spoke {i:02}");
        entities.push(json!({"type": "Theme", "name": name}));
        links.push(
            json!({"from": "Invented Hub", "type": "related_to", "to": name, "note": filler(400)}),
        );
    }
    let first = call(
        &client,
        "remember",
        json!({"entities": entities, "links": links}),
    )
    .await;
    assert_eq!(first.is_error, Some(false), "{}", text_of(&first));
    let hub = handle_after(&text_of(&first), "nodes ");
    let mut docs = Vec::new();
    for i in 0..3 {
        let result = call(
            &client,
            "remember",
            json!({"text": format!("Invented note {i}."), "entities": [{"type": "Theme", "name": "Invented Hub"}]}),
        )
        .await;
        assert_eq!(result.is_error, Some(false), "{}", text_of(&result));
        docs.push(handle_after(&text_of(&result), "doc "));
    }

    let prefix = format!("→ more: read {hub} offset ");
    let mut offsets = vec![0_u32];
    let mut lines = Vec::new();
    let mut arguments = json!({"handle": hub});
    let mut pages = 0;
    loop {
        let result = call(&client, "read", arguments).await;
        assert_eq!(result.is_error, Some(false), "{}", text_of(&result));
        let page = text_of(&result);
        assert!(page.chars().count() <= 10_000);
        pages += 1;
        lines.extend(page.lines().map(str::to_owned));
        let Some(next) = page.lines().last().unwrap().strip_prefix(&prefix) else {
            break;
        };
        let next: u32 = next.parse().unwrap();
        assert!(next > *offsets.last().unwrap());
        offsets.push(next);
        arguments = json!({"handle": hub, "offset": next});
    }
    assert!(pages >= 3, "{pages}");
    let spokes: Vec<&str> = lines
        .iter()
        .filter_map(|l| l.strip_prefix("-related_to-> "))
        .map(|l| l.split(' ').next().unwrap())
        .collect();
    assert_eq!(spokes.len(), 49);
    assert_eq!(
        spokes
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        49
    );
    for doc in &docs {
        let entry = format!("{doc} ");
        assert_eq!(lines.iter().filter(|l| l.starts_with(&entry)).count(), 1);
    }

    let past = call(&client, "read", json!({"handle": hub, "offset": u32::MAX})).await;
    assert_eq!(past.is_error, Some(true));
    assert!(
        text_of(&past).contains("offset: offset_out_of_range"),
        "{}",
        text_of(&past)
    );

    let tools = client.list_all_tools().await.unwrap();
    let read = tools.into_iter().find(|t| t.name == "read").unwrap();
    assert!(read.description.unwrap().contains("node cards"));
    let offset = read.input_schema["properties"]["offset"]["description"]
        .as_str()
        .unwrap();
    assert!(offset.contains("node card"), "{offset}");
}

#[tokio::test]
async fn recall_stays_within_the_default_budget_and_more_handles_open() {
    tokio::time::timeout(Duration::from_secs(60), read_from_more())
        .await
        .expect("recall or read did not finish");
}

async fn read_from_more() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "tiers").await;
    let entities: Vec<_> = (0..45)
        .map(|i| {
            json!({"type": "Theme", "name": format!("Invented Lantern {i:02}"),
                "summary": format!("kilnmarker {}", filler(389))})
        })
        .collect();
    let result = call(&client, "remember", json!({"entities": entities})).await;
    assert_eq!(result.is_error, Some(false), "{}", text_of(&result));
    for i in 0..25 {
        let text = format!("Entry {i}. kilnmarker {}", filler(3_000));
        let result = call(&client, "remember", json!({"text": text})).await;
        assert_eq!(result.is_error, Some(false), "{}", text_of(&result));
    }

    let out = text_of(&call(&client, "recall", json!({"query": "kilnmarker"})).await);
    assert!(out.chars().count() <= 20_000, "{}", out.chars().count());
    let more: Vec<&str> = out
        .lines()
        .skip_while(|l| *l != "## more")
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .collect();
    for prefix in ["n:", "d:"] {
        let line = more.iter().find(|l| l.starts_with(prefix)).expect(&out);
        let handle = line.split(' ').next().unwrap();
        let page = call(&client, "read", json!({"handle": handle})).await;
        assert_eq!(page.is_error, Some(false), "{}", text_of(&page));
        assert!(text_of(&page).contains(handle), "{}", text_of(&page));
    }
}
