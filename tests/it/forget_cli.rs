use crate::common;

use std::io::Cursor;
use std::net::SocketAddr;
use std::path::Path;

use common::{TestService, device_token, http, spawn_cloud, spawn_service};
use hippocampus::cli::CliError;
use hippocampus::cli::forget::{ForgetArgs, run_with};
use hippocampus::cli::sync::SERVICE_DOWN;
use hippocampus::schemas::config::Config;
use hippocampus::schemas::{ForgetPreview, ForgetResponse};
use hippocampus::services::{Captured, MemoryService, SemanticService};
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::sqlite::SqliteStorage;
use serde_json::json;
use std::sync::Arc;
use tempfile::TempDir;
use uuid::Uuid;

struct Fx {
    _dir: TempDir,
    service: TestService,
    node: String,
    me: String,
}

async fn fx() -> Fx {
    let dir = TempDir::new().unwrap();
    let (node, me) = seed(dir.path()).await;
    let service = spawn_service(dir.path()).await;
    Fx {
        _dir: dir,
        service,
        node,
        me,
    }
}

async fn seed(dir: &Path) -> (String, String) {
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&dir.join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input = serde_json::from_value(json!({
        "text": "Met Zorvak Telemar by the pier today.",
        "entities": [
            {"type": "Person", "name": "Zorvak Telemar", "summary": "A fisher."},
            {"type": "Self", "name": "Me"}
        ]
    }))
    .unwrap();
    let out = memory.remember(input, "test").await.unwrap();
    storage.close().await;
    (out.nodes[0].handle.clone(), out.nodes[1].handle.clone())
}

fn body(handle: &str, v: u8, confirm: Option<Uuid>) -> Option<String> {
    Some(json!({"v": v, "handle": handle, "confirm": confirm}).to_string())
}

async fn post(addr: SocketAddr, body: Option<String>) -> common::Http {
    http(addr, "/v1/forget", None, None, body).await
}

fn preview_of(text: &str) -> ForgetPreview {
    match serde_json::from_str(text).unwrap() {
        ForgetResponse::Preview(p) => p,
        ForgetResponse::Done(_) => panic!("expected preview"),
    }
}

#[tokio::test]
async fn preview_then_confirm_returns_200() {
    let f = fx().await;
    let reply = post(f.service.addr, body(&f.node, 1, None)).await;
    assert_eq!(reply.status, 200);
    let preview = preview_of(&reply.body);
    assert!(preview.label.starts_with("Zorvak Telemar"));
    let done = post(f.service.addr, body(&f.node, 1, Some(preview.target_id))).await;
    assert_eq!(done.status, 200);
    assert!(done.body.contains("\"status\":\"done\""));
}

#[tokio::test]
async fn unsupported_version_is_422() {
    let f = fx().await;
    assert_eq!(
        post(f.service.addr, body(&f.node, 2, None)).await.status,
        422
    );
}

#[tokio::test]
async fn self_node_is_400() {
    let f = fx().await;
    let reply = post(f.service.addr, body(&f.me, 1, None)).await;
    assert_eq!(reply.status, 400);
    assert!(reply.body.contains("not_forgettable"));
}

#[tokio::test]
async fn malformed_and_unknown_handles() {
    let f = fx().await;
    assert_eq!(post(f.service.addr, body("zz", 1, None)).await.status, 400);
    assert_eq!(
        post(f.service.addr, body("n:zzzzzz", 1, None)).await.status,
        404
    );
    assert_eq!(post(f.service.addr, Some("{".into())).await.status, 400);
}

#[tokio::test]
async fn forgotten_handle_is_410() {
    let f = fx().await;
    let preview = preview_of(&post(f.service.addr, body(&f.node, 1, None)).await.body);
    post(f.service.addr, body(&f.node, 1, Some(preview.target_id))).await;
    assert_eq!(
        post(f.service.addr, body(&f.node, 1, None)).await.status,
        410
    );
}

#[tokio::test]
async fn stale_confirm_is_409() {
    let f = fx().await;
    let reply = post(f.service.addr, body(&f.node, 1, Some(Uuid::now_v7()))).await;
    assert_eq!(reply.status, 409);
    assert!(reply.body.contains("changed"));
}

#[tokio::test]
async fn oversized_body_is_413() {
    let f = fx().await;
    let big = json!({"v": 1, "handle": "n".repeat(5000)}).to_string();
    assert_eq!(post(f.service.addr, Some(big)).await.status, 413);
}

#[tokio::test]
async fn cloud_router_has_no_forget_route() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let (_, token) = device_token(&cloud, "dev").await;
    let reply = http(
        cloud.addr,
        "/v1/forget",
        Some(&token),
        None,
        body("n:abcdef", 2, None),
    )
    .await;
    assert_eq!(reply.status, 404);
    cloud.shutdown.cancel();
}

fn config(addr: SocketAddr) -> Config {
    let mut config = Config::default();
    config.local.addr = addr;
    config
}

async fn cli(
    addr: SocketAddr,
    handle: &str,
    yes: bool,
    input: &'static str,
    tty: bool,
) -> (Result<(), CliError>, String) {
    let config = config(addr);
    let args = ForgetArgs {
        handle: handle.to_owned(),
        yes,
        with_documents: false,
        conversation: false,
    };
    tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let result = run_with(&config, &args, Cursor::new(input), &mut out, tty);
        (result, String::from_utf8(out).unwrap())
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn cli_without_terminal_needs_yes() {
    let f = fx().await;
    let (result, out) = cli(f.service.addr, &f.node, false, "", false).await;
    assert!(matches!(result, Err(CliError::NoTerminal)));
    assert!(out.is_empty());
}

#[tokio::test]
async fn cli_wrong_word_aborts_without_writing() {
    let f = fx().await;
    let (result, out) = cli(f.service.addr, &f.node, false, "yes\n", true).await;
    assert!(matches!(result, Err(CliError::Forget(_))));
    assert!(out.contains("Zorvak Telemar"));
    assert!(out.contains("Type \"forget\" to confirm"));
    let again = post(f.service.addr, body(&f.node, 1, None)).await;
    assert_eq!(again.status, 200);
}

#[tokio::test]
async fn cli_confirm_word_forgets() {
    let f = fx().await;
    let (result, out) = cli(f.service.addr, &f.node, false, "forget\n", true).await;
    result.unwrap();
    assert!(out.contains("Forgotten: 1 redacts queued for sync"));
    assert_eq!(
        post(f.service.addr, body(&f.node, 1, None)).await.status,
        410
    );
}

#[tokio::test]
async fn cli_yes_forgets_without_prompt() {
    let f = fx().await;
    let (result, out) = cli(f.service.addr, &f.node, true, "", false).await;
    result.unwrap();
    assert!(!out.contains("Type"));
    let (again, _) = cli(f.service.addr, &f.node, true, "", false).await;
    match again {
        Err(CliError::Forget(m)) => assert_eq!(m, "already forgotten"),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn cli_service_down_reports_service_down() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let (result, _) = cli(addr, "n:abcdef", true, "", false).await;
    match result {
        Err(CliError::Sync(m)) => assert_eq!(m, SERVICE_DOWN),
        other => panic!("unexpected {other:?}"),
    }
}

const SESSION: &str = "7f1d2c3b-0a4e-4c5d-9e8f-112233445566";

async fn seed_conversation(dir: &Path) {
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&dir.join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage, Arc::new(SemanticService::off()))
        .await
        .unwrap()
        .with_blobs(BlobStore::beside(&dir.join("h.db")));
    let raw = concat!(
        "{\"type\":\"user\",\"message\":{\"content\":\"Plan a kite day\"},\"timestamp\":\"2026-01-02T10:00:00.000Z\"}\n",
        "{\"type\":\"assistant\",\"message\":{\"content\":\"Sure.\"},\"timestamp\":\"2026-01-02T10:00:05.000Z\"}\n"
    );
    memory
        .capture(Captured {
            session_id: SESSION.into(),
            project: None,
            raw: raw.as_bytes().to_vec(),
        })
        .await
        .unwrap();
}

async fn conversation_cli(addr: SocketAddr, session: &str) -> (Result<(), CliError>, String) {
    let config = config(addr);
    let args = ForgetArgs {
        handle: session.to_owned(),
        yes: true,
        with_documents: false,
        conversation: true,
    };
    tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let result = run_with(&config, &args, Cursor::new(""), &mut out, false);
        (result, String::from_utf8(out).unwrap())
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn forget_conversation_via_cli() {
    let dir = TempDir::new().unwrap();
    seed_conversation(dir.path()).await;
    let service = spawn_service(dir.path()).await;
    let (result, out) = conversation_cli(service.addr, &SESSION[..8]).await;
    result.unwrap();
    assert!(out.contains(&format!("conversation {SESSION} (claude-code)")));
    assert!(out.contains("raw transcripts: 1"));
    assert!(out.contains("Forgotten: "));
    let (again, _) = conversation_cli(service.addr, SESSION).await;
    match again {
        Err(CliError::Forget(m)) => assert_eq!(m, "already forgotten"),
        other => panic!("unexpected {other:?}"),
    }
    let (unknown, _) = conversation_cli(service.addr, "deadbeef-0000").await;
    match unknown {
        Err(CliError::Forget(m)) => assert_eq!(m, "no conversation has this session id"),
        other => panic!("unexpected {other:?}"),
    }
    let (short, _) = conversation_cli(service.addr, "7f1d2c").await;
    assert!(matches!(short, Err(CliError::Forget(_))));
}

#[test]
fn conversation_conflicts_with_documents() {
    use clap::Parser;
    let parsed = hippocampus::cli::Cli::try_parse_from([
        "hippocampus",
        "forget",
        "--conversation",
        "--with-documents",
        "abcdefgh",
    ]);
    assert!(parsed.is_err());
}
