use crate::common;

use std::io::Cursor;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use common::{TestService, device_token, http, spawn_cloud, spawn_service};
use hippocampus::cli::CliError;
use hippocampus::cli::merge::{MergeArgs, run_with};
use hippocampus::cli::sync::SERVICE_DOWN;
use hippocampus::schemas::config::Config;
use hippocampus::schemas::{MergePair, MergePreview, MergeResponse};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::Storage;
use hippocampus::storage::sqlite::SqliteStorage;
use serde_json::json;
use tempfile::TempDir;
use uuid::Uuid;

struct Fx {
    dir: TempDir,
    service: TestService,
    pottery: String,
    ceramics: String,
    me: String,
}

async fn fx() -> Fx {
    let dir = TempDir::new().unwrap();
    let (pottery, ceramics, me) = seed(dir.path()).await;
    let service = spawn_service(dir.path()).await;
    Fx {
        dir,
        service,
        pottery,
        ceramics,
        me,
    }
}

async fn seed(dir: &Path) -> (String, String, String) {
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&dir.join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let first = remember(
        &memory,
        json!({"text": "Invented note about Pottery.",
               "entities": [{"type": "Theme", "name": "Pottery"}, {"type": "Self", "name": "Me"}]}),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let second = remember(
        &memory,
        json!({"text": "Invented note about Ceramics.",
               "entities": [{"type": "Theme", "name": "Ceramics", "aliases": ["ceramica"]}]}),
    )
    .await;
    storage.close().await;
    (first.0, second.0, first.1)
}

async fn remember(memory: &MemoryService, input: serde_json::Value) -> (String, String) {
    let out = memory
        .remember(serde_json::from_value(input).unwrap(), "test")
        .await
        .unwrap();
    let last = out.nodes.last().unwrap().handle.clone();
    (out.nodes[0].handle.clone(), last)
}

fn body(a: &str, b: &str, v: u8, confirm: Option<MergePair>) -> Option<String> {
    Some(json!({"v": v, "a": a, "b": b, "confirm": confirm}).to_string())
}

async fn post(addr: SocketAddr, body: Option<String>) -> common::Http {
    http(addr, "/v1/merge", None, None, body).await
}

fn preview_of(text: &str) -> MergePreview {
    match serde_json::from_str(text).unwrap() {
        MergeResponse::Preview(p) => p,
        other => panic!("expected preview, got {other:?}"),
    }
}

async fn merge_rows(dir: &Path) -> i64 {
    let opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(dir.join("h.db"))
        .read_only(true);
    let pool = sqlx::SqlitePool::connect_with(opts).await.unwrap();
    let n =
        sqlx::query_scalar("SELECT count(*) FROM changes WHERE entity = 'node' AND op = 'merge'")
            .fetch_one(&pool)
            .await
            .unwrap();
    pool.close().await;
    n
}

#[tokio::test]
async fn preview_then_confirm_returns_200() {
    let f = fx().await;
    let reply = post(f.service.addr, body(&f.pottery, &f.ceramics, 1, None)).await;
    assert_eq!(reply.status, 200);
    assert!(reply.body.contains("\"status\":\"preview\""));
    let preview = preview_of(&reply.body);
    let done = post(
        f.service.addr,
        body(&f.ceramics, &f.pottery, 1, Some(preview.pair)),
    )
    .await;
    assert_eq!(done.status, 200);
    assert!(done.body.contains("\"status\":\"done\""));
    assert_eq!(merge_rows(f.dir.path()).await, 1);
}

#[tokio::test]
async fn second_merge_answers_already_without_writing() {
    let f = fx().await;
    let p = preview_of(
        &post(f.service.addr, body(&f.pottery, &f.ceramics, 1, None))
            .await
            .body,
    );
    post(
        f.service.addr,
        body(&f.pottery, &f.ceramics, 1, Some(p.pair)),
    )
    .await;
    let again = post(f.service.addr, body(&f.pottery, &f.ceramics, 1, None)).await;
    assert_eq!(again.status, 200);
    assert!(again.body.contains("\"status\":\"already\""));
    assert_eq!(merge_rows(f.dir.path()).await, 1);
}

#[tokio::test]
async fn error_codes_map_to_statuses() {
    let f = fx().await;
    let addr = f.service.addr;
    let status = |a: &str, b: &str, v| {
        let body = body(a, b, v, None);
        async move { post(addr, body).await.status }
    };
    assert_eq!(status(&f.pottery, "n:zzzzzz", 1).await, 404);
    assert_eq!(status(&f.pottery, "zz", 1).await, 400);
    assert_eq!(status(&f.pottery, &f.pottery, 1).await, 400);
    assert_eq!(status(&f.pottery, &f.me, 1).await, 400);
    assert_eq!(status(&f.pottery, &f.ceramics, 2).await, 422);
    assert_eq!(post(addr, Some("{".into())).await.status, 400);
    let stale = MergePair {
        survivor: Uuid::now_v7(),
        loser: Uuid::now_v7(),
    };
    let reply = post(addr, body(&f.pottery, &f.ceramics, 1, Some(stale))).await;
    assert_eq!(reply.status, 409);
    assert!(reply.body.contains("changed"));
}

#[tokio::test]
async fn forgotten_node_is_410() {
    let f = fx().await;
    let preview = http(
        f.service.addr,
        "/v1/forget",
        None,
        None,
        Some(json!({"v": 1, "handle": f.ceramics}).to_string()),
    )
    .await;
    let target: serde_json::Value = serde_json::from_str(&preview.body).unwrap();
    http(
        f.service.addr,
        "/v1/forget",
        None,
        None,
        Some(json!({"v": 1, "handle": f.ceramics, "confirm": target["target_id"]}).to_string()),
    )
    .await;
    let reply = post(f.service.addr, body(&f.pottery, &f.ceramics, 1, None)).await;
    assert_eq!(reply.status, 410);
}

#[tokio::test]
async fn cloud_router_has_no_merge_profile_or_doctor_route() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let (_, token) = device_token(&cloud, "dev").await;
    let reply = http(
        cloud.addr,
        "/v1/merge",
        Some(&token),
        None,
        body("n:abcdef", "n:fedcba", 1, None),
    )
    .await;
    assert_eq!(reply.status, 404);
    for path in ["/v1/profile", "/v1/doctor"] {
        let reply = http(cloud.addr, path, Some(&token), None, None).await;
        assert_eq!(reply.status, 404, "{path}");
    }
    cloud.shutdown.cancel();
}

fn config(addr: SocketAddr) -> Config {
    let mut config = Config::default();
    config.local.addr = addr;
    config
}

async fn cli(
    addr: SocketAddr,
    a: &str,
    b: &str,
    yes: bool,
    input: &'static str,
    tty: bool,
) -> (Result<(), CliError>, String) {
    let config = config(addr);
    let args = MergeArgs {
        a: a.to_owned(),
        b: b.to_owned(),
        yes,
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
    let (result, out) = cli(f.service.addr, &f.pottery, &f.ceramics, false, "", false).await;
    let err = result.unwrap_err();
    assert!(matches!(err, CliError::NoTerminalMerge));
    assert!(err.to_string().contains("--yes"));
    assert!(out.is_empty());
}

#[tokio::test]
async fn cli_wrong_word_aborts_without_a_change_row() {
    let f = fx().await;
    let (result, out) = cli(
        f.service.addr,
        &f.pottery,
        &f.ceramics,
        false,
        "yes\n",
        true,
    )
    .await;
    assert!(matches!(result, Err(CliError::Merge(_))));
    assert!(out.contains("Ceramics") && out.contains("Pottery"));
    assert!(out.contains("Type \"merge\" to confirm"));
    assert_eq!(merge_rows(f.dir.path()).await, 0);
}

#[tokio::test]
async fn cli_confirm_word_and_yes_merge() {
    let f = fx().await;
    let (result, out) = cli(
        f.service.addr,
        &f.ceramics,
        &f.pottery,
        false,
        "merge\n",
        true,
    )
    .await;
    result.unwrap();
    assert!(out.contains("Merged into"));
    assert_eq!(merge_rows(f.dir.path()).await, 1);
    let (again, out) = cli(f.service.addr, &f.pottery, &f.ceramics, true, "", false).await;
    again.unwrap();
    assert!(out.contains("Already merged"));
    assert_eq!(merge_rows(f.dir.path()).await, 1);
}

#[tokio::test]
async fn cli_yes_merges_without_prompt() {
    let f = fx().await;
    let (result, out) = cli(f.service.addr, &f.pottery, &f.ceramics, true, "", false).await;
    result.unwrap();
    assert!(!out.contains("Type"));
    assert_eq!(merge_rows(f.dir.path()).await, 1);
}

#[tokio::test]
async fn cli_service_down_reports_service_down() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let (result, _) = cli(addr, "n:abcdef", "n:fedcba", true, "", false).await;
    match result {
        Err(CliError::Sync(m)) => assert_eq!(m, SERVICE_DOWN),
        other => panic!("unexpected {other:?}"),
    }
}
