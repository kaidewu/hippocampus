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
    assert_eq!(INSTRUCTIONS.chars().count(), 1_333);
    assert!(INSTRUCTIONS.chars().count() < 1_500);
    for tool in client.list_all_tools().await.unwrap() {
        let desc = tool.description.expect("description");
        assert!(desc.chars().count() < 4_096, "{}", tool.name);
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
