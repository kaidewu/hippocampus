use crate::common;

use common::{call, mcp_client, spawn_service, text_of};
use serde_json::json;
use tempfile::TempDir;

const ZERO: &str = "0000000000000.00000";

fn rev_of(line: &str) -> String {
    line.rsplit("rev ").next().unwrap().trim().to_owned()
}

fn english(len: usize) -> String {
    "The quiet harbor town was calm and the people there were kind to everyone. "
        .repeat(len / 70 + 1)
        .chars()
        .take(len)
        .collect()
}

#[tokio::test]
async fn empty_brief_lists_five_zero_revs() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    let out = call(&client, "brief", json!({})).await;
    assert_eq!(out.is_error, Some(false));
    let text = text_of(&out);
    assert_eq!(text.matches(&format!("rev {ZERO}")).count(), 5, "{text}");
    assert!(text.contains("## lexicon (0)"), "{text}");
}

#[tokio::test]
async fn write_conflict_and_retry_flow() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    let args = |content: &str, base: &str| json!({"section": "identity", "content": content, "base_rev": base});

    let first = call(&client, "update_persona", args("I am a calm cook.", ZERO)).await;
    assert_eq!(first.is_error, Some(false));
    let line = text_of(&first);
    assert!(line.starts_with("ok · identity · rev "), "{line}");
    let r1 = rev_of(&line);

    let brief = text_of(&call(&client, "brief", json!({})).await);
    assert!(
        brief.contains(&format!("## identity · rev {r1}\nI am a calm cook.")),
        "{brief}"
    );

    let stale = call(&client, "update_persona", args("I am a loud cook.", ZERO)).await;
    assert_eq!(stale.is_error, Some(true));
    let text = text_of(&stale);
    assert!(text.starts_with("conflict:"), "{text}");
    assert!(
        text.contains(&r1) && text.contains("I am a calm cook."),
        "{text}"
    );

    let second = call(&client, "update_persona", args("I am a loud cook.", &r1)).await;
    assert_eq!(second.is_error, Some(false));
    assert_ne!(rev_of(&text_of(&second)), r1);
}

#[tokio::test]
async fn rejections_are_is_error_results() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    let profile = call(
        &client,
        "update_persona",
        json!({"section": "profile", "content": "Hello.", "base_rev": ZERO}),
    )
    .await;
    assert_eq!(profile.is_error, Some(true));
    assert!(text_of(&profile).contains("section: user_only"));

    let long = call(
        &client,
        "update_persona",
        json!({"section": "identity", "content": "a".repeat(1_501), "base_rev": ZERO}),
    )
    .await;
    assert_eq!(long.is_error, Some(true));
    let text = text_of(&long);
    assert!(
        text.contains("content: too_long") && text.contains("condense"),
        "{text}"
    );
}

#[tokio::test]
async fn term_shows_in_lexicon() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    let saved = call(
        &client,
        "remember",
        json!({"text": "She says diptongo when we part.", "entities": [
            {"type": "Term", "name": "Soft goodbye", "aliases": ["diptongo"], "summary": "A gentle way to say goodbye."}
        ]}),
    )
    .await;
    assert_eq!(saved.is_error, Some(false), "{}", text_of(&saved));
    let brief = text_of(&call(&client, "brief", json!({})).await);
    assert!(
        brief.contains("\"diptongo\" → Soft goodbye: A gentle way to say goodbye."),
        "{brief}"
    );
}

#[tokio::test]
async fn brief_stays_under_20k_and_read_returns_omitted_section() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let client = mcp_client(svc.addr, "alpha").await;
    let entities: Vec<_> = (0..40)
        .map(|i| json!({"type": "Term", "name": format!("Lexeme {i:02}"), "aliases": [format!("expr{i:02}")], "summary": english(1_200)}))
        .collect();
    let saved = call(
        &client,
        "remember",
        json!({"text": "A list of my words.", "entities": entities}),
    )
    .await;
    assert_eq!(saved.is_error, Some(false), "{}", text_of(&saved));
    let sections = [
        "identity",
        "ideology_values",
        "tastes_likes",
        "dislikes_boundaries",
        "communication_patterns",
    ];
    let mut tastes = String::new();
    for s in sections {
        let content = english(1_450);
        let r = call(
            &client,
            "update_persona",
            json!({"section": s, "content": content, "base_rev": ZERO}),
        )
        .await;
        assert_eq!(r.is_error, Some(false), "{}", text_of(&r));
        if s == "tastes_likes" {
            tastes = content;
        }
    }
    let brief = text_of(&call(&client, "brief", json!({})).await);
    assert!(brief.chars().count() <= 20_000, "{}", brief.chars().count());
    for i in 0..40 {
        assert!(brief.contains(&format!("Lexeme {i:02}")), "{i}");
    }
    assert!(brief.contains(" · omitted, "), "{brief}");
    let page = text_of(&call(&client, "read", json!({"handle": "p:tastes_likes"})).await);
    assert!(page.starts_with("p:tastes_likes · rev "), "{page}");
    assert!(page.contains(&tastes));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_clients_yield_one_winner() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let addr = svc.addr;
    let tasks: Vec<_> = (0..8)
        .map(|i| {
            tokio::spawn(async move {
                let client = mcp_client(addr, &format!("c{i}")).await;
                let r = call(
                    &client,
                    "update_persona",
                    json!({"section": "identity", "content": format!("Variant number {i}."), "base_rev": ZERO}),
                )
                .await;
                (r.is_error, text_of(&r))
            })
        })
        .collect();
    let mut ok = 0;
    let mut conflicts = 0;
    for t in tasks {
        let (err, text) = t.await.unwrap();
        if err == Some(false) && text.starts_with("ok · identity") {
            ok += 1;
        } else if err == Some(true) && text.starts_with("conflict:") {
            conflicts += 1;
        }
    }
    assert_eq!((ok, conflicts), (1, 7));
}
