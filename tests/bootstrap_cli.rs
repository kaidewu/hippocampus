mod common;
mod replica;

use std::sync::{Arc, Mutex, OnceLock};

use common::{TestCloud, cloud_link, device_token, ms_timing, spawn_cloud, sync_service_with};
use hippocampus::cli::CliError;
use hippocampus::cli::bootstrap::render;
use hippocampus::cli::cloud::bootstrap_with;
use hippocampus::cli::config::ConfigFile;
use hippocampus::cli::logging::log_filter;
use hippocampus::cli::sync::render_status;
use hippocampus::schemas::SyncStatus;
use hippocampus::schemas::config::Config;
use hippocampus::schemas::sync::Progress;
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::sync::client::SyncClient;
use replica::Replica;
use serde_json::json;
use tempfile::TempDir;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;
use tracing::Level;
use tracing_subscriber::layer::SubscriberExt;

struct Rig {
    rt: Runtime,
    cloud: TestCloud,
    home: TempDir,
    _data: TempDir,
}

impl Rig {
    fn new() -> Self {
        let rt = Runtime::new().unwrap();
        let data = tempfile::tempdir().unwrap();
        let cloud = rt.block_on(spawn_cloud(data.path()));
        Self {
            rt,
            cloud,
            home: tempfile::tempdir().unwrap(),
            _data: data,
        }
    }

    fn file(&self) -> ConfigFile {
        ConfigFile::at(self.home.path().join("config.json"))
    }

    fn db(&self) -> std::path::PathBuf {
        self.home.path().join("local.db")
    }

    fn linked_config(&self) -> (ConfigFile, String) {
        let (id, token) = self.rt.block_on(device_token(&self.cloud, "laptop"));
        let config = Config {
            db: Some(self.db()),
            cloud: Some(cloud_link(&self.cloud, id, &token)),
            ..Config::default()
        };
        let file = self.file();
        file.save(&config).unwrap();
        (file, token)
    }

    fn seed_cloud(&self, r: &Replica, names: &[&str]) {
        self.rt.block_on(async {
            for name in names {
                r.remember(json!({
                    "text": format!("{name} stopped by."),
                    "entities": [{"type": "Person", "name": name, "summary": "Invented guest."}]
                }))
                .await;
            }
            let (id, token) = device_token(&self.cloud, "seed").await;
            let client = SyncClient::new(&cloud_link(&self.cloud, id, &token)).unwrap();
            let sync = sync_service_with(
                r.memory.clone(),
                r.storage.clone(),
                client,
                BlobStore::beside(&r.path),
                ms_timing(),
            );
            sync.run_cycle(&CancellationToken::new()).await.unwrap();
        });
    }

    fn local_cursor(&self) -> i64 {
        self.rt.block_on(async {
            let s = SqliteStorage::open(&self.db()).await.unwrap();
            let cursor = s.pull_cursor().await.unwrap();
            s.close().await;
            cursor
        })
    }
}

fn run(file: &ConfigFile, tty: bool) -> Result<String, CliError> {
    let mut out = Vec::new();
    bootstrap_with(file, tty, &mut out)?;
    Ok(String::from_utf8(out).unwrap())
}

#[test]
fn render_progress_lines() {
    assert_eq!(render(&Progress::Pushed { done: 120 }), "pushed 120");
    assert_eq!(
        render(&Progress::Changes {
            cursor: 1500,
            head: 3012
        }),
        "changes 1500/3012"
    );
    assert_eq!(
        render(&Progress::Blobs {
            done: 12,
            total: 36
        }),
        "blobs 12/36"
    );
}

#[test]
fn cloud_bootstrap_not_linked() {
    let home = tempfile::tempdir().unwrap();
    let file = ConfigFile::at(home.path().join("config.json"));
    let err = run(&file, false).unwrap_err();
    assert!(matches!(&err, CliError::Sync(m) if m == "not linked"));
}

#[test]
fn cloud_bootstrap_resumes() {
    let rig = Rig::new();
    let (file, _) = rig.linked_config();
    let cloud_dev = rig.rt.block_on(Replica::open());
    rig.seed_cloud(&cloud_dev, &["Ona Reed", "Teo Brandt"]);
    let first = run(&file, false).unwrap();
    assert!(first.contains("bootstrap complete: pulled"), "{first}");
    let cursor = rig.local_cursor();
    assert_eq!(
        cursor,
        rig.rt.block_on(rig.cloud.storage.changes_head()).unwrap()
    );

    rig.seed_cloud(&cloud_dev, &["Mia Voss"]);
    let second = run(&file, false).unwrap();
    assert!(second.contains("duplicates 0"), "{second}");
    assert!(!second.contains("changes 0/"), "{second}");
    let head = rig.rt.block_on(rig.cloud.storage.changes_head()).unwrap();
    assert!(head > cursor);
    assert_eq!(rig.local_cursor(), head);
}

#[test]
fn bootstrap_refuses_when_locked() {
    let rig = Rig::new();
    let (file, _) = rig.linked_config();
    let held = rig.rt.block_on(SqliteStorage::open(&rig.db())).unwrap();
    let err = run(&file, false).unwrap_err();
    assert!(matches!(err, CliError::ServiceRunning));
    drop(held);
}

#[test]
fn bootstrap_tty_overwrites_line() {
    let rig = Rig::new();
    let (file, _) = rig.linked_config();
    let cloud_dev = rig.rt.block_on(Replica::open());
    rig.seed_cloud(&cloud_dev, &["Ona Reed"]);
    let out = run(&file, true).unwrap();
    assert!(out.contains("\rchanges "), "{out:?}");
    assert!(
        !out.contains("changes 0/") || !out.contains("\nchanges "),
        "{out:?}"
    );
    assert!(out.contains("bootstrap complete"), "{out:?}");
}

#[test]
fn bootstrap_stops_with_resume_hint() {
    let rig = Rig::new();
    let (file, _) = rig.linked_config();
    let mut config = file.load().unwrap().unwrap();
    config.cloud.as_mut().unwrap().url = "http://127.0.0.1:1".into();
    file.save(&config).unwrap();
    let err = run(&file, false).unwrap_err();
    let CliError::Sync(message) = err else {
        panic!("{err}")
    };
    assert!(
        message.starts_with("bootstrap stopped at 0/0: "),
        "{message}"
    );
    assert!(message.contains("resume with hippocampus cloud bootstrap"));
}

#[test]
fn status_prints_blobs_missing() {
    let mut status = SyncStatus {
        linked: true,
        url: Some("http://10.0.0.5:7474".into()),
        pending: 0,
        cursor: 4,
        last_success_ms: None,
        last_error: None,
        next_attempt_ms: None,
        halted: false,
        blobs_missing: 0,
    };
    assert!(!render_status(&status, 0).contains("blobs missing"));
    status.blobs_missing = 7;
    assert!(render_status(&status, 0).contains("blobs missing  7\n"));
}

#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn captured_logs() -> &'static Buf {
    static BUF: OnceLock<Buf> = OnceLock::new();
    BUF.get_or_init(|| {
        let buf = Buf::default();
        let writer = buf.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish()
            .with(log_filter(Level::TRACE));
        let _ = tracing::subscriber::set_global_default(subscriber);
        buf
    })
}

#[test]
fn bootstrap_logs_counts_only() {
    let buf = captured_logs();
    let rig = Rig::new();
    let (file, token) = rig.linked_config();
    let cloud_dev = rig.rt.block_on(Replica::open());
    rig.seed_cloud(&cloud_dev, &["Ona Reed", "Teo Brandt"]);
    run(&file, false).unwrap();
    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("bootstrap complete"), "{logs}");
    assert!(logs.contains("pulled="), "{logs}");
    for needle in [
        "Ona Reed",
        "Teo Brandt",
        "stopped by",
        "Invented guest",
        "Bearer",
    ] {
        assert!(!logs.contains(needle), "{needle} leaked: {logs}");
    }
    assert!(
        !logs.contains(&token) && !logs.contains("hpd_"),
        "token leaked"
    );
}
