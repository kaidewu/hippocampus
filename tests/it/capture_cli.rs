use crate::common;

use std::ffi::OsString;
use std::io::Cursor;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{http, spawn_cloud, spawn_service, spawn_service_with, wait_until};
use hippocampus::api::auth::{Access, TokenDigest};
use hippocampus::cli::CliError;
use hippocampus::cli::capture::{HOOK_SNIPPET, run_with};
use hippocampus::schemas::config::Config;
use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;

const SESSION: &str = "7f1d2c3b-0a4e-4c5d-9e8f-112233445566";
const CANARY: &str = "zqxkanarywombat";

fn config(dir: &Path, addr: SocketAddr) -> Config {
    let mut config = Config {
        db: Some(dir.join("h.db")),
        ..Config::default()
    };
    config.local.addr = addr;
    config
}

fn dead_addr() -> SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap()
}

fn write_transcript(dir: &Path) -> PathBuf {
    let path = dir.join(format!("{SESSION}.jsonl"));
    let raw = format!(
        "{{\"type\":\"user\",\"message\":{{\"content\":\"Plan a kite day {CANARY}\"}},\"timestamp\":\"2026-01-02T10:00:00.000Z\"}}\n\
         {{\"type\":\"assistant\",\"message\":{{\"content\":\"Sure.\"}},\"timestamp\":\"2026-01-02T10:00:05.000Z\"}}\n"
    );
    std::fs::write(&path, raw).unwrap();
    path
}

fn hook_json(session: &str, transcript: &Path) -> String {
    serde_json::json!({
        "session_id": session,
        "transcript_path": transcript,
        "cwd": "/work/kite-cwd",
        "hook_event_name": "SessionEnd",
    })
    .to_string()
}

async fn capture(config: Config, stdin: String, project_dir: Option<&str>) -> Result<(), CliError> {
    let project_dir = project_dir.map(OsString::from);
    tokio::task::spawn_blocking(move || run_with(&config, Cursor::new(stdin), project_dir, 42))
        .await
        .unwrap()
}

fn spool_path(dir: &Path) -> PathBuf {
    dir.join("capture").join(format!("{SESSION}.json"))
}

async fn conversation_count(dir: &Path) -> i64 {
    let options = SqliteConnectOptions::new()
        .filename(dir.join("h.db"))
        .read_only(true);
    let Ok(pool) = SqlitePool::connect_with(options).await else {
        return 0;
    };
    let n = sqlx::query("SELECT count(*) FROM conversations")
        .fetch_one(&pool)
        .await
        .map_or(0, |r| r.get(0));
    pool.close().await;
    n
}

#[tokio::test]
async fn service_down_exits_ok_and_spools() {
    let dir = TempDir::new().unwrap();
    let transcript = write_transcript(dir.path());
    let started = Instant::now();
    capture(
        config(dir.path(), dead_addr()),
        hook_json(SESSION, &transcript),
        None,
    )
    .await
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(1));
    let spool = spool_path(dir.path());
    let content = std::fs::read_to_string(&spool).unwrap();
    assert!(!content.contains(CANARY));
    assert!(content.contains(SESSION));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&spool), 0o600);
        assert_eq!(mode(spool.parent().unwrap()), 0o700);
    }
    let leftovers = std::fs::read_dir(spool.parent().unwrap()).unwrap().count();
    assert_eq!(leftovers, 1);
}

#[tokio::test]
async fn hung_service_returns_within_deadline() {
    let dir = TempDir::new().unwrap();
    let transcript = write_transcript(dir.path());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hold = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });
    let started = Instant::now();
    capture(
        config(dir.path(), addr),
        hook_json(SESSION, &transcript),
        None,
    )
    .await
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(spool_path(dir.path()).exists());
    hold.abort();
}

#[tokio::test]
async fn service_up_captures_after_settle() {
    let dir = TempDir::new().unwrap();
    let transcript = write_transcript(dir.path());
    let service = spawn_service(dir.path()).await;
    capture(
        config(dir.path(), service.addr),
        hook_json(SESSION, &transcript),
        None,
    )
    .await
    .unwrap();
    let started = Instant::now();
    wait_until("conversation stored", || async {
        conversation_count(dir.path()).await == 1
    })
    .await;
    assert!(started.elapsed() < Duration::from_secs(5));
    wait_until("spool removed", || async {
        !spool_path(dir.path()).exists()
    })
    .await;
    service.shutdown.cancel();
}

#[tokio::test]
async fn restart_drains_spool() {
    let dir = TempDir::new().unwrap();
    let transcript = write_transcript(dir.path());
    capture(
        config(dir.path(), dead_addr()),
        hook_json(SESSION, &transcript),
        None,
    )
    .await
    .unwrap();
    assert!(spool_path(dir.path()).exists());
    let service = spawn_service(dir.path()).await;
    wait_until("startup drain", || async {
        conversation_count(dir.path()).await == 1
    })
    .await;
    service.shutdown.cancel();
}

#[tokio::test]
async fn bad_stdin_is_capture_error() {
    let dir = TempDir::new().unwrap();
    let transcript = write_transcript(dir.path());
    let bad = [
        "not json".to_owned(),
        r#"{"transcript_path":"/x/y.jsonl"}"#.to_owned(),
        hook_json("../x", &transcript),
        hook_json(SESSION, Path::new("relative/s.jsonl")),
    ];
    for stdin in bad {
        let result = capture(config(dir.path(), dead_addr()), stdin, None).await;
        assert!(matches!(result, Err(CliError::Capture(_))), "{result:?}");
    }
    assert!(!dir.path().join("capture").exists());
}

#[tokio::test]
async fn project_from_env_then_cwd() {
    let dir = TempDir::new().unwrap();
    let transcript = write_transcript(dir.path());
    let project = |dir: &Path| {
        let spool = std::fs::read_to_string(spool_path(dir)).unwrap();
        serde_json::from_str::<serde_json::Value>(&spool).unwrap()["project"]
            .as_str()
            .map(str::to_owned)
    };
    let stdin = hook_json(SESSION, &transcript);
    capture(
        config(dir.path(), dead_addr()),
        stdin.clone(),
        Some("/work/kite-env"),
    )
    .await
    .unwrap();
    assert_eq!(project(dir.path()).as_deref(), Some("kite-env"));
    capture(config(dir.path(), dead_addr()), stdin, None)
        .await
        .unwrap();
    assert_eq!(project(dir.path()).as_deref(), Some("kite-cwd"));
}

#[test]
fn hook_print_snippet_shape() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_hippocampus"))
        .args(["hook", "print"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout, HOOK_SNIPPET);
    let json: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let entry = &json["hooks"]["SessionEnd"][0];
    assert!(entry.get("matcher").is_none());
    assert_eq!(
        entry["hooks"][0],
        serde_json::json!({"type": "command", "command": "hippocampus capture", "timeout": 10})
    );
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains(".claude/settings.json"));
    assert!(!stderr.contains("~/.claude"));
}

#[tokio::test]
async fn capture_route_absent_on_cloud() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let (_, token) = common::device_token(&cloud, "dev").await;
    let reply = http(
        cloud.addr,
        "/v1/capture",
        Some(&token),
        None,
        Some(String::new()),
    )
    .await;
    assert_eq!(reply.status, 404);
    cloud.shutdown.cancel();
}

#[tokio::test]
async fn capture_route_needs_token_when_set() {
    let dir = TempDir::new().unwrap();
    let digest = TokenDigest::of("s3cret-token");
    let service = spawn_service_with(dir.path(), move |port| Access {
        token: Some(digest),
        ..Access::loopback(port)
    })
    .await;
    let anon = http(service.addr, "/v1/capture", None, None, Some(String::new())).await;
    assert_eq!(anon.status, 401);
    let ok = http(
        service.addr,
        "/v1/capture",
        Some("s3cret-token"),
        None,
        Some(String::new()),
    )
    .await;
    assert_eq!(ok.status, 200);
    service.shutdown.cancel();
}

#[tokio::test]
async fn capture_route_rejects_foreign_origin() {
    let dir = TempDir::new().unwrap();
    let service = spawn_service(dir.path()).await;
    let reply = http(
        service.addr,
        "/v1/capture",
        None,
        Some("http://evil.example"),
        Some(String::new()),
    )
    .await;
    assert_eq!(reply.status, 403);
    service.shutdown.cancel();
}
