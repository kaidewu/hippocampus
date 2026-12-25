use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use common::{call, mcp_client, spawn_service, text_of};
use hippocampus::cli::CliError;
use hippocampus::cli::backup::run_with;
use hippocampus::domain::text_hash;
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::sqlite::SqliteStorage;
use serde_json::json;
use sqlx::sqlite::SqliteConnectOptions;
use tempfile::TempDir;

async fn seeded() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("h.db");
    SqliteStorage::open(&db).await.unwrap().close().await;
    (dir, db)
}

async fn backup(db: &Path, dest: Option<PathBuf>) -> (Result<(), CliError>, String) {
    let db = db.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let result = run_with(&db, dest.as_deref(), &mut out);
        (result, String::from_utf8(out).unwrap())
    })
    .await
    .unwrap()
}

fn path_in(out: &str) -> PathBuf {
    let rest = out.strip_prefix("backup written: ").unwrap();
    PathBuf::from(&rest[..rest.rfind(" (").unwrap()])
}

async fn integrity(path: &Path) -> String {
    let opts = SqliteConnectOptions::new().filename(path).read_only(true);
    let pool = sqlx::SqlitePool::connect_with(opts).await.unwrap();
    let result = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    result
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test]
async fn backup_while_service_runs() {
    let dir = TempDir::new().unwrap();
    let service = spawn_service(dir.path()).await;
    let client = mcp_client(service.addr, "writer").await;
    let stop = Arc::new(AtomicBool::new(false));
    let written = Arc::new(AtomicUsize::new(0));
    let (stop_in, written_in) = (stop.clone(), written.clone());
    let writer = tokio::spawn(async move {
        let mut n = 0;
        while !stop_in.load(Ordering::SeqCst) {
            let args = json!({"text": format!("Invented kiln note number {n}.")});
            let reply = call(&client, "remember", args).await;
            assert!(!text_of(&reply).is_empty());
            written_in.fetch_add(1, Ordering::SeqCst);
            n += 1;
        }
        n
    });
    while written.load(Ordering::SeqCst) < 3 {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let (result, out) = backup(&dir.path().join("h.db"), None).await;
    stop.store(true, Ordering::SeqCst);
    assert!(writer.await.unwrap() >= 3);
    result.unwrap();
    let copy = path_in(&out);
    assert_eq!(integrity(&copy).await, "ok");
    let restore = TempDir::new().unwrap();
    std::fs::copy(&copy, restore.path().join("h.db")).unwrap();
    SqliteStorage::open(&restore.path().join("h.db"))
        .await
        .unwrap()
        .close()
        .await;
    service.shutdown.cancel();
}

#[tokio::test]
async fn default_dest_in_backups_dir_0600_dir_0700() {
    let (dir, db) = seeded().await;
    let (result, out) = backup(&db, None).await;
    result.unwrap();
    let copy = path_in(&out);
    assert_eq!(copy.parent().unwrap(), dir.path().join("backups"));
    let name = copy.file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("h-") && name.ends_with("Z.db"), "{name}");
    assert!(out.contains("MiB") && out.contains(" ms)"));
    #[cfg(unix)]
    {
        assert_eq!(mode(&copy), 0o600);
        assert_eq!(mode(copy.parent().unwrap()), 0o700);
    }
    assert_eq!(integrity(&copy).await, "ok");
    assert!(!out.contains("not included"));
}

#[tokio::test]
async fn existing_dest_refused() {
    let (dir, db) = seeded().await;
    let dest = dir.path().join("mine.db");
    std::fs::write(&dest, "keep me").unwrap();
    let (result, _) = backup(&db, Some(dest.clone())).await;
    let err = result.unwrap_err();
    assert!(matches!(err, CliError::Storage(_)));
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "keep me");
}

#[tokio::test]
async fn dest_dir_gets_default_name() {
    let (_dir, db) = seeded().await;
    let out_dir = TempDir::new().unwrap();
    let (result, out) = backup(&db, Some(out_dir.path().to_path_buf())).await;
    result.unwrap();
    let copy = path_in(&out);
    assert_eq!(copy.parent().unwrap(), out_dir.path());
    assert!(
        copy.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("h-")
    );
    assert_eq!(integrity(&copy).await, "ok");
}

#[tokio::test]
async fn named_file_dest_is_used_as_given() {
    let (_dir, db) = seeded().await;
    let out_dir = TempDir::new().unwrap();
    let dest = out_dir.path().join("exact.db");
    let (result, out) = backup(&db, Some(dest.clone())).await;
    result.unwrap();
    assert_eq!(path_in(&out), dest);
    assert_eq!(integrity(&dest).await, "ok");
}

#[tokio::test]
async fn missing_parent_refused() {
    let (dir, db) = seeded().await;
    let dest = dir.path().join("nope").join("x.db");
    let (result, _) = backup(&db, Some(dest.clone())).await;
    assert!(matches!(result, Err(CliError::Backup(_))));
    assert!(!dest.parent().unwrap().exists());
}

#[tokio::test]
async fn missing_source_refused() {
    let dir = TempDir::new().unwrap();
    let (result, _) = backup(&dir.path().join("absent.db"), None).await;
    assert!(matches!(result, Err(CliError::Backup(_))));
    assert!(!dir.path().join("backups").exists());
}

#[tokio::test]
async fn reports_blobs_not_included() {
    let (dir, db) = seeded().await;
    let store = BlobStore::beside(&db);
    for body in ["invented blob one", "invented blob two"] {
        store.put(&text_hash(body), body.as_bytes()).unwrap();
    }
    let (result, out) = backup(&db, None).await;
    result.unwrap();
    assert!(out.contains("not included: blobs in"), "{out}");
    assert!(out.contains("(2 files,"));
    assert!(out.contains(&dir.path().join("blobs").display().to_string()));
    let copy = path_in(&out);
    assert!(!copy.parent().unwrap().join("blobs").exists());
}
