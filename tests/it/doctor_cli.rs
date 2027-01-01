use crate::common;

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use axum::routing::get;
use axum::{Json, Router};
use common::spawn_service;
use hippocampus::cli::CliError;
use hippocampus::cli::doctor::disk::Encryption;
use hippocampus::cli::doctor::run_with;
use hippocampus::domain::change::{PAYLOAD_V, PersonaSet};
use hippocampus::domain::{Change, ChangeRecord, Hlc, PersonaSection, persona_id};
use hippocampus::schemas::config::{Config, LocalConfig};
use hippocampus::schemas::{DOCTOR_V, DoctorReport, SemanticState, SyncStatus};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::Storage;
use hippocampus::storage::sqlite::SqliteStorage;
use tempfile::TempDir;
use uuid::Uuid;

fn dead_addr() -> SocketAddr {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

fn config(dir: &Path, addr: SocketAddr) -> Config {
    let local = LocalConfig {
        addr,
        ..LocalConfig::default()
    };
    Config {
        db: Some(dir.join("h.db")),
        model_dir: Some(dir.join("model")),
        local,
        ..Config::default()
    }
}

async fn doctor(config: Config, probe: Encryption) -> (Result<(), CliError>, String) {
    tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let result = run_with(&config, move |_| probe, &mut out);
        (result, String::from_utf8(out).unwrap())
    })
    .await
    .unwrap()
}

fn status(linked: bool, halted: bool) -> SyncStatus {
    SyncStatus {
        linked,
        url: linked.then(|| "http://cloud.invalid".to_owned()),
        pending: 0,
        cursor: 0,
        last_success_ms: None,
        last_error: None,
        next_attempt_ms: None,
        halted,
        blobs_missing: 0,
    }
}

fn report(version: &str) -> DoctorReport {
    DoctorReport {
        v: DOCTOR_V,
        version: version.to_owned(),
        semantic: SemanticState::Off,
        quick_check: true,
        purge_pending: false,
        losers: Vec::new(),
    }
}

async fn stub(status: SyncStatus, report: Option<DoctorReport>) -> SocketAddr {
    let mut router =
        Router::new().route("/v1/sync/status", get(move || async move { Json(status) }));
    if let Some(report) = report {
        router = router.route("/v1/doctor", get(move || async move { Json(report) }));
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await });
    addr
}

async fn create_db(dir: &Path) {
    SqliteStorage::open(&dir.join("h.db"))
        .await
        .unwrap()
        .close()
        .await;
}

#[tokio::test]
async fn all_pass_exit_0() {
    let dir = TempDir::new().unwrap();
    let service = spawn_service(dir.path()).await;
    let (result, out) = doctor(config(dir.path(), service.addr), Encryption::On).await;
    result.unwrap();
    for line in [
        "PASS  service",
        "PASS  version",
        "PASS  database",
        "PASS  sync",
    ] {
        assert!(out.contains(line), "{out}");
    }
    assert!(
        out.contains("WARN  model") && out.contains("model fetch"),
        "{out}"
    );
    assert!(
        out.contains("PASS  encryption") && out.contains("PASS  persona"),
        "{out}"
    );
    assert!(!out.contains("FAIL"), "{out}");
}

#[tokio::test]
async fn service_down_is_fail_and_db_checks_run_in_process() {
    let dir = TempDir::new().unwrap();
    create_db(dir.path()).await;
    let (result, out) = doctor(config(dir.path(), dead_addr()), Encryption::On).await;
    assert!(matches!(result, Err(CliError::DoctorFailed(1))), "{out}");
    assert!(out.contains("FAIL  service"), "{out}");
    assert!(out.contains("SKIP  version"), "{out}");
    assert!(out.contains("PASS  database"), "{out}");
    assert!(out.contains("PASS  persona"), "{out}");
}

#[tokio::test]
async fn halted_sync_is_fail() {
    let dir = TempDir::new().unwrap();
    let addr = stub(status(true, true), Some(report(env!("CARGO_PKG_VERSION")))).await;
    let (result, out) = doctor(config(dir.path(), addr), Encryption::On).await;
    assert!(matches!(result, Err(CliError::DoctorFailed(1))), "{out}");
    assert!(out.contains("FAIL  sync"), "{out}");
    assert!(out.contains("hippocampus cloud relink <url>"), "{out}");
    assert!(out.contains("PASS  service"), "{out}");
}

#[tokio::test]
async fn encryption_off_warns_exit_0() {
    let dir = TempDir::new().unwrap();
    let service = spawn_service(dir.path()).await;
    let (result, out) = doctor(config(dir.path(), service.addr), Encryption::Off).await;
    result.unwrap();
    assert!(out.contains("WARN  encryption"), "{out}");
    assert!(out.contains("FileVault/BitLocker/LUKS (D7.1)"), "{out}");
}

#[tokio::test]
async fn unknown_encryption_warns() {
    let dir = TempDir::new().unwrap();
    let service = spawn_service(dir.path()).await;
    let probe = Encryption::Unknown("probe unavailable");
    let (result, out) = doctor(config(dir.path(), service.addr), probe).await;
    result.unwrap();
    assert!(out.contains("WARN  encryption"), "{out}");
    assert!(out.contains("cannot tell (probe unavailable)"), "{out}");
}

fn set(n: u128, device: &str, ms: u64, content: &str, client: &str) -> ChangeRecord {
    let payload = PersonaSet {
        v: PAYLOAD_V,
        section: PersonaSection::Profile,
        content: content.into(),
        client: client.into(),
        base_rev: Hlc::ZERO.encode(),
    };
    ChangeRecord {
        change_id: Uuid::from_u128(n),
        device_id: device.into(),
        hlc: Hlc { ms, counter: 0 },
        change: Change::PersonaSet(persona_id(PersonaSection::Profile), payload),
    }
}

#[tokio::test]
async fn persona_losers_listed_without_content() {
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let winner = set(
        1,
        "dev-b",
        2_000,
        "Invented profile: likes kites. Ivo Lind.",
        "cli",
    );
    let loser = set(
        2,
        "dev-a",
        1_000,
        "Invented profile: likes Pia Lund.",
        "claude-code",
    );
    memory.apply(&[winner]).await.unwrap();
    memory.apply(&[loser]).await.unwrap();
    drop(memory);
    storage.close().await;
    drop(storage);
    let service = spawn_service(dir.path()).await;
    let (result, out) = doctor(config(dir.path(), service.addr), Encryption::On).await;
    result.unwrap();
    assert!(out.contains("WARN  persona"), "{out}");
    assert!(out.contains("profile rev "), "{out}");
    assert!(out.contains("device dev-a client claude-code"), "{out}");
    for secret in ["kites", "Ivo", "Lind", "Pia", "Invented"] {
        assert!(!out.contains(secret), "{out}");
    }
}

#[tokio::test]
async fn older_service_404_warns() {
    let dir = TempDir::new().unwrap();
    let addr = stub(status(false, false), None).await;
    let (result, out) = doctor(config(dir.path(), addr), Encryption::On).await;
    result.unwrap();
    assert!(
        out.contains("WARN  version") && out.contains("older"),
        "{out}"
    );
    assert!(out.contains("SKIP  database"), "{out}");
    assert!(out.contains("SKIP  persona"), "{out}");
    assert!(out.contains("PASS  sync"), "{out}");
}

#[tokio::test]
async fn version_mismatch_warns() {
    let dir = TempDir::new().unwrap();
    let addr = stub(status(false, false), Some(report("0.0.0-other"))).await;
    let (result, out) = doctor(config(dir.path(), addr), Encryption::On).await;
    result.unwrap();
    assert!(
        out.contains("WARN  version") && out.contains("0.0.0-other"),
        "{out}"
    );
    assert!(out.contains("restart the service"), "{out}");
}

#[tokio::test]
async fn missing_db_fails_and_creates_nothing() {
    let dir = TempDir::new().unwrap();
    let (result, out) = doctor(config(dir.path(), dead_addr()), Encryption::On).await;
    assert!(matches!(result, Err(CliError::DoctorFailed(2))), "{out}");
    assert!(
        out.contains("FAIL  database") && out.contains("hippocampus init"),
        "{out}"
    );
    assert!(out.contains("SKIP  persona"), "{out}");
    assert!(!dir.path().join("h.db").exists());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn db_mode_0644_warns() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let service = spawn_service(dir.path()).await;
    let db = dir.path().join("h.db");
    std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o644)).unwrap();
    let (result, out) = doctor(config(dir.path(), service.addr), Encryption::On).await;
    result.unwrap();
    assert!(
        out.contains("WARN  database") && out.contains("0644"),
        "{out}"
    );
}

#[tokio::test]
async fn locked_db_in_down_mode_warns() {
    let dir = TempDir::new().unwrap();
    let held = SqliteStorage::open(&dir.path().join("h.db")).await.unwrap();
    let (result, out) = doctor(config(dir.path(), dead_addr()), Encryption::On).await;
    assert!(matches!(result, Err(CliError::DoctorFailed(1))), "{out}");
    assert!(
        out.contains("WARN  database") && out.contains("in use, retry"),
        "{out}"
    );
    assert!(out.contains("SKIP  persona"), "{out}");
    held.close().await;
}

#[tokio::test]
async fn dismissed_loser_not_listed() {
    let dir = TempDir::new().unwrap();
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    memory
        .apply(&[set(1, "dev-b", 2_000, "Invented profile winner.", "cli")])
        .await
        .unwrap();
    memory
        .apply(&[set(
            2,
            "dev-a",
            1_000,
            "Invented profile loser.",
            "claude-code",
        )])
        .await
        .unwrap();
    drop(memory);
    storage.close().await;
    drop(storage);
    let down = doctor(config(dir.path(), dead_addr()), Encryption::On)
        .await
        .1;
    assert!(down.contains("WARN  persona"), "{down}");
    let storage: Arc<dyn Storage> =
        Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    memory
        .dismiss_loser(hippocampus::schemas::DismissRequest {
            v: 1,
            section: PersonaSection::Profile,
            rev: Hlc {
                ms: 1_000,
                counter: 0,
            }
            .encode(),
            device: "dev-a".into(),
        })
        .await
        .unwrap();
    drop(memory);
    storage.close().await;
    drop(storage);
    let down = doctor(config(dir.path(), dead_addr()), Encryption::On)
        .await
        .1;
    assert!(down.contains("PASS  persona"), "{down}");
    assert!(!down.contains("dev-a"), "{down}");
    let service = spawn_service(dir.path()).await;
    let (_, up) = doctor(config(dir.path(), service.addr), Encryption::On).await;
    assert!(up.contains("PASS  persona"), "{up}");
    assert!(!up.contains("dev-a"), "{up}");
}
