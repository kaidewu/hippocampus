use crate::common;

use std::io::Cursor;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{TestService, http_bytes, spawn_service};
use hippocampus::cli::CliError;
use hippocampus::cli::profile::{MARKER_DRAFT, run_with};
use hippocampus::cli::sync::SERVICE_DOWN;
use hippocampus::schemas::config::Config;
use hippocampus::schemas::{ProfileResponse, ProfileView};
use tempfile::TempDir;

const PROFILE: &str = "Invented profile: likes kites.";

struct Fx {
    dir: TempDir,
    service: TestService,
}

async fn fx() -> Fx {
    let dir = TempDir::new().unwrap();
    let service = spawn_service(dir.path()).await;
    Fx { dir, service }
}

async fn view(addr: SocketAddr) -> ProfileView {
    let reply = http_bytes(addr, "GET", "/v1/profile", None, None, None).await;
    serde_json::from_slice(&reply.body).unwrap()
}

async fn put(addr: SocketAddr, content: &str, base_rev: &str) -> (u16, String) {
    let body = serde_json::json!({"v": 1, "content": content, "base_rev": base_rev});
    let reply = http_bytes(
        addr,
        "PUT",
        "/v1/profile",
        None,
        None,
        Some(body.to_string().into_bytes()),
    )
    .await;
    (reply.status, String::from_utf8(reply.body).unwrap())
}

fn put_blocking(addr: SocketAddr, content: &str, base_rev: &str) {
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
    let body = serde_json::json!({"v": 1, "content": content, "base_rev": base_rev});
    agent
        .put(&format!("http://{addr}/v1/profile"))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .unwrap();
}

async fn change_count(dir: &Path) -> i64 {
    let opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(dir.join("h.db"))
        .read_only(true);
    let pool = sqlx::SqlitePool::connect_with(opts).await.unwrap();
    let n = sqlx::query_scalar("SELECT count(*) FROM changes")
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    n
}

async fn cli<E>(
    addr: SocketAddr,
    data_dir: &Path,
    tty: bool,
    input: &'static str,
    editor: E,
) -> (Result<(), CliError>, String)
where
    E: Fn(&Path) -> std::io::Result<bool> + Send + 'static,
{
    let mut config = Config::default();
    config.local.addr = addr;
    let data_dir = data_dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let result = run_with(
            &config,
            &data_dir,
            tty,
            &editor,
            Cursor::new(input),
            &mut out,
        );
        (result, String::from_utf8(out).unwrap())
    })
    .await
    .unwrap()
}

fn writes(text: &'static str) -> impl Fn(&Path) -> std::io::Result<bool> + Send + 'static {
    move |path| {
        std::fs::write(path, text)?;
        Ok(true)
    }
}

fn long_text() -> String {
    "kite ".repeat(400)
}

fn drafts(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("profile-draft-")
        })
        .collect()
}

#[tokio::test]
async fn round_trip_through_editor() {
    let f = fx().await;
    let (result, out) = cli(f.service.addr, f.dir.path(), true, "", writes(PROFILE)).await;
    result.unwrap();
    assert!(out.contains("profile saved"));
    assert_eq!(view(f.service.addr).await.content.as_deref(), Some(PROFILE));
}

#[tokio::test]
async fn editor_nonzero_aborts() {
    let f = fx().await;
    let (result, _) = cli(f.service.addr, f.dir.path(), true, "", |path| {
        std::fs::write(path, PROFILE)?;
        Ok(false)
    })
    .await;
    assert!(matches!(result, Err(CliError::Profile(_))));
    assert_eq!(view(f.service.addr).await.content, None);
    assert!(drafts(f.dir.path()).is_empty());
}

#[tokio::test]
async fn empty_is_noop() {
    let f = fx().await;
    let before = change_count(f.dir.path()).await;
    let (result, out) = cli(f.service.addr, f.dir.path(), true, "", writes("  \n\n")).await;
    result.unwrap();
    assert!(out.contains("profile is empty; nothing saved"));
    assert_eq!(change_count(f.dir.path()).await, before);
}

#[tokio::test]
async fn unchanged_is_noop_no_request() {
    let f = fx().await;
    let rev = view(f.service.addr).await.rev;
    assert_eq!(put(f.service.addr, PROFILE, &rev).await.0, 200);
    let before = change_count(f.dir.path()).await;
    let (result, out) = cli(f.service.addr, f.dir.path(), true, "", |_| Ok(true)).await;
    result.unwrap();
    assert!(out.contains("profile unchanged"));
    assert_eq!(change_count(f.dir.path()).await, before);
}

#[tokio::test]
async fn conflict_reopens_with_markers() {
    let f = fx().await;
    let addr = f.service.addr;
    let rev = view(addr).await.rev;
    let calls = AtomicUsize::new(0);
    let seen = std::sync::Arc::new(Mutex::new(String::new()));
    let seen_in = seen.clone();
    let (result, out) = cli(addr, f.dir.path(), true, "", move |path| {
        if calls.fetch_add(1, Ordering::SeqCst) == 0 {
            std::fs::write(path, "Invented local draft.")?;
            put_blocking(addr, "Invented remote text.", &rev);
        } else {
            *seen_in.lock().unwrap() = std::fs::read_to_string(path)?;
        }
        Ok(true)
    })
    .await;
    result.unwrap();
    assert!(out.contains("changed on another device"));
    let seen = seen.lock().unwrap().clone();
    assert!(seen.starts_with("Invented remote text."));
    assert!(seen.contains(MARKER_DRAFT));
    assert!(seen.ends_with("Invented local draft.\n"));
    let saved = view(addr).await.content.unwrap();
    assert_eq!(saved, "Invented remote text.\n\nInvented local draft.");
    assert!(!saved.contains(MARKER_DRAFT));
}

#[tokio::test]
async fn too_long_then_fixed() {
    let f = fx().await;
    let calls = AtomicUsize::new(0);
    let (result, out) = cli(f.service.addr, f.dir.path(), true, "y\n", move |path| {
        if calls.fetch_add(1, Ordering::SeqCst) == 0 {
            std::fs::write(path, long_text())?;
        } else {
            assert!(std::fs::read_to_string(path)?.starts_with("kite kite"));
            std::fs::write(path, PROFILE)?;
        }
        Ok(true)
    })
    .await;
    result.unwrap();
    assert!(out.contains("Edit again? [Y/n]"));
    assert!(out.contains("profile saved"));
    assert_eq!(view(f.service.addr).await.content.as_deref(), Some(PROFILE));
    assert!(drafts(f.dir.path()).is_empty());
}

#[tokio::test]
async fn abort_keeps_draft_0600() {
    let f = fx().await;
    let long = long_text();
    let written = long.clone();
    let (result, out) = cli(f.service.addr, f.dir.path(), true, "n\n", move |path| {
        std::fs::write(path, &written)?;
        Ok(true)
    })
    .await;
    assert!(matches!(result, Err(CliError::Profile(_))));
    let kept = drafts(f.dir.path());
    assert_eq!(kept.len(), 1);
    assert!(out.contains(&kept[0].display().to_string()));
    assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), long);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&kept[0]).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    assert_eq!(view(f.service.addr).await.content, None);
}

#[tokio::test]
async fn transport_error_after_editor_keeps_draft() {
    let f = fx().await;
    let shutdown = f.service.shutdown.clone();
    let (result, out) = cli(f.service.addr, f.dir.path(), true, "", move |path| {
        std::fs::write(path, PROFILE)?;
        shutdown.cancel();
        std::thread::sleep(std::time::Duration::from_millis(300));
        Ok(true)
    })
    .await;
    match result {
        Err(CliError::Sync(m)) => assert_eq!(m, SERVICE_DOWN),
        other => panic!("unexpected {other:?}"),
    }
    let kept = drafts(f.dir.path());
    assert_eq!(kept.len(), 1);
    assert!(out.contains("draft kept at"));
    assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), PROFILE);
}

#[tokio::test]
async fn temp_dir_removed_and_0700() {
    let f = fx().await;
    let record = std::sync::Arc::new(Mutex::new(None::<(PathBuf, u32, u32)>));
    let record_in = record.clone();
    let (result, _) = cli(f.service.addr, f.dir.path(), true, "", move |path| {
        let dir = path.parent().unwrap().to_path_buf();
        #[cfg(unix)]
        let modes = {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            (mode(&dir), mode(path))
        };
        #[cfg(not(unix))]
        let modes = (0o700, 0o600);
        *record_in.lock().unwrap() = Some((dir, modes.0, modes.1));
        std::fs::write(path, PROFILE)?;
        Ok(true)
    })
    .await;
    result.unwrap();
    let (dir, dir_mode, file_mode) = record.lock().unwrap().clone().unwrap();
    assert_eq!((dir_mode, file_mode), (0o700, 0o600));
    assert!(!dir.exists());
}

#[tokio::test]
async fn service_down_before_editor() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let dir = TempDir::new().unwrap();
    let called = std::sync::Arc::new(AtomicUsize::new(0));
    let called_in = called.clone();
    let (result, _) = cli(addr, dir.path(), true, "", move |_| {
        called_in.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    })
    .await;
    match result {
        Err(CliError::Sync(m)) => assert_eq!(m, SERVICE_DOWN),
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(called.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn non_tty_refused() {
    let f = fx().await;
    let called = std::sync::Arc::new(AtomicUsize::new(0));
    let called_in = called.clone();
    let (result, out) = cli(f.service.addr, f.dir.path(), false, "", move |_| {
        called_in.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    })
    .await;
    let err = result.unwrap_err();
    assert!(matches!(err, CliError::NoEditorTerminal));
    let message = err.to_string();
    assert!(!message.contains("--password-stdin") && !message.contains("--yes"));
    assert!(out.is_empty());
    assert_eq!(called.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn http_put_conflict_and_too_long() {
    let f = fx().await;
    let addr = f.service.addr;
    let rev = view(addr).await.rev;
    assert_eq!(put(addr, PROFILE, &rev).await.0, 200);
    let (status, body) = put(addr, "Invented other.", &rev).await;
    assert_eq!(status, 200);
    match serde_json::from_str(&body).unwrap() {
        ProfileResponse::Conflict { content, .. } => assert_eq!(content.as_deref(), Some(PROFILE)),
        other => panic!("unexpected {other:?}"),
    }
    let current = view(addr).await.rev;
    let (status, body) = put(addr, &long_text(), &current).await;
    assert_eq!(status, 422);
    assert!(body.contains("too_long"));
}
