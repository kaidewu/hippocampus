use std::path::Path;

use hippocampus::cli::config::ConfigFile;
use hippocampus::cli::init::{DbState, InitArgs, ModelState, init, render};
use hippocampus::recall::{E5_SMALL_INT8, ModelError, ModelManager, ModelPaths};
use hippocampus::storage::Storage;
use hippocampus::storage::sqlite::SqliteStorage;
use sqlx::sqlite::SqlitePoolOptions;
use tempfile::TempDir;

fn args(dir: &Path) -> InitArgs {
    InitArgs {
        db: Some(dir.join("h.db")),
        model_dir: Some(dir.join("model")),
        token: false,
    }
}

fn ok_fetch(dir: &Path) -> Result<ModelPaths, ModelError> {
    Ok(ModelPaths {
        model: dir.join("model.onnx"),
        tokenizer: dir.join("tokenizer.json"),
    })
}

fn failing_fetch(dir: &Path) -> Result<ModelPaths, ModelError> {
    ModelManager::with_source(dir, "http://127.0.0.1:9", &E5_SMALL_INT8).fetch()
}

async fn scalar(db: &Path, sql: &'static str) -> i64 {
    let pool = SqlitePoolOptions::new()
        .connect(&format!("sqlite://{}", db.display()))
        .await
        .unwrap();
    let n = sqlx::query_scalar(sql).fetch_one(&pool).await.unwrap();
    pool.close().await;
    n
}

#[test]
fn clean_dir_creates_config_db_and_survives_download_failure() {
    let tmp = TempDir::new().unwrap();
    let file = ConfigFile::at(tmp.path().join("cfg/config.json"));
    let report = init(&file, &args(tmp.path()), failing_fetch).unwrap();
    assert!(report.config_written);
    assert_eq!(report.db_state, DbState::Created);
    assert_eq!(report.model, ModelState::Off("download"));
    assert!(file.path().is_file());
    assert!(tmp.path().join("h.db").is_file());
    let out = render(&report);
    assert!(out.contains("semantic search off: download failed; retry: hippocampus model fetch"));
    assert!(out.contains(
        "claude mcp add --transport http hippocampus --scope user http://127.0.0.1:7473/mcp"
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(file.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rerun_is_idempotent_and_writes_no_changes() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("config.json");
    let a = args(tmp.path());
    let run = |path: std::path::PathBuf, a: InitArgs| {
        tokio::task::spawn_blocking(move || init(&ConfigFile::at(path), &a, ok_fetch))
    };
    let a2 = InitArgs {
        db: a.db.clone(),
        model_dir: a.model_dir.clone(),
        token: false,
    };
    run(path.clone(), a).await.unwrap().unwrap();
    let db = tmp.path().join("h.db");
    let meta = scalar(&db, "SELECT COUNT(*) FROM local_meta").await;
    let bytes = std::fs::read(&path).unwrap();
    let report = run(path.clone(), a2).await.unwrap().unwrap();
    assert!(!report.config_written);
    assert_eq!(report.db_state, DbState::Existing);
    assert_eq!(report.model, ModelState::Ready);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(scalar(&db, "SELECT COUNT(*) FROM local_meta").await, meta);
    assert_eq!(scalar(&db, "SELECT COUNT(*) FROM changes").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn existing_db_keeps_rows_and_device_id() {
    let tmp = TempDir::new().unwrap();
    let file = ConfigFile::at(tmp.path().join("config.json"));
    let db = tmp.path().join("h.db");
    let storage = SqliteStorage::open(&db).await.unwrap();
    let device = storage.device_id().to_owned();
    storage.close().await;
    drop(storage);
    let pool = SqlitePoolOptions::new()
        .connect(&format!("sqlite://{}", db.display()))
        .await
        .unwrap();
    sqlx::query("INSERT INTO local_meta (key, value) VALUES ('invented', 'kept')")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;

    let a = args(tmp.path());
    let report = tokio::task::spawn_blocking(move || init(&file, &a, ok_fetch))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.db_state, DbState::Existing);
    let kept = scalar(
        &db,
        "SELECT COUNT(*) FROM local_meta WHERE key = 'invented'",
    )
    .await;
    assert_eq!(kept, 1);
    let pool = SqlitePoolOptions::new()
        .connect(&format!("sqlite://{}", db.display()))
        .await
        .unwrap();
    let same: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM local_meta WHERE value = ?1")
        .bind(&device)
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert_eq!(same, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn db_held_by_a_running_service_is_in_use() {
    let tmp = TempDir::new().unwrap();
    let file = ConfigFile::at(tmp.path().join("config.json"));
    let a = args(tmp.path());
    let held = SqliteStorage::open(&tmp.path().join("h.db")).await.unwrap();
    let report = tokio::task::spawn_blocking(move || init(&file, &a, ok_fetch))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.db_state, DbState::InUse);
    held.close().await;
}

#[test]
fn token_flag_is_stable_and_reaches_the_snippet() {
    let tmp = TempDir::new().unwrap();
    let file = ConfigFile::at(tmp.path().join("config.json"));
    let a = InitArgs {
        token: true,
        ..args(tmp.path())
    };
    let first = init(&file, &a, ok_fetch).unwrap();
    let token = first.token.clone().unwrap();
    assert!(token.starts_with("hpl_") && token.len() == 68);
    assert!(render(&first).contains(&format!("Authorization: Bearer {token}")));
    let again = init(&file, &a, ok_fetch).unwrap();
    assert_eq!(again.token.as_deref(), Some(token.as_str()));
    assert!(!again.config_written);
    assert!(file.load().unwrap().unwrap().local.token.is_some());
}

#[test]
fn relative_paths_are_stored_absolute_and_model_dir_is_passed() {
    let tmp = TempDir::new().unwrap();
    let file = ConfigFile::at(tmp.path().join("config.json"));
    let a = InitArgs {
        db: Some("rel_test_db/h.db".into()),
        model_dir: Some("rel_test_model".into()),
        token: false,
    };
    let mut seen = None;
    let report = init(&file, &a, |dir| {
        seen = Some(dir.to_path_buf());
        ok_fetch(dir)
    });
    let _ = std::fs::remove_dir_all("rel_test_db");
    let report = report.unwrap();
    assert!(report.db.is_absolute() && report.model_dir.is_absolute());
    assert_eq!(seen.as_deref(), Some(report.model_dir.as_path()));
    let config = file.load().unwrap().unwrap();
    assert_eq!(config.db.as_deref(), Some(report.db.as_path()));
    assert_eq!(
        config.model_dir.as_deref(),
        Some(report.model_dir.as_path())
    );
}

#[test]
fn broken_config_aborts_without_touching_anything() {
    let tmp = TempDir::new().unwrap();
    let path = tmp.path().join("config.json");
    std::fs::write(&path, r#"{"local":{"addr":5}}"#).unwrap();
    let file = ConfigFile::at(&path);
    assert!(init(&file, &args(tmp.path()), ok_fetch).is_err());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        r#"{"local":{"addr":5}}"#
    );
    assert!(!tmp.path().join("h.db").exists());
}
