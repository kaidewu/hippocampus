//! `cloud ca`, and recovery from a wrong certificate without a restart.

use std::fs;
use std::sync::Arc;

use hippocampus::cli::cloud_ca::{CaError, export};
use hippocampus::domain::AuthorityCert;
use hippocampus::schemas::SyncErrorKind;
use hippocampus::schemas::config::{CloudLink, Config};
use hippocampus::services::{Captured, MemoryService, SemanticService, SyncService};
use hippocampus::storage::Storage;
use hippocampus::storage::blob::{BlobStore, hex_digest};
use hippocampus::sync::client::SyncClient;
use hippocampus::sync::schedule::SyncTiming;
use serde_json::json;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::common::certs::{LOOPBACK_NAMES, TestAuthority};
use crate::common::tls::spawn_front;
use crate::common::{
    cloud_link, device_token, ms_timing, spawn_cloud, sync_service_with, wait_until,
};
use crate::replica::Replica;

const TOKEN: &str = "hpd_invented";

fn linked(authority: Option<AuthorityCert>) -> Config {
    Config {
        cloud: Some(CloudLink {
            url: "https://cloud.lan:7474".into(),
            token: TOKEN.into(),
            token_id: Uuid::from_u128(1),
            authority,
        }),
        ..Config::default()
    }
}

#[test]
fn export_writes_one_certificate_and_its_fingerprint() {
    let authority = TestAuthority::new("Test root").cert;
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("authority.crt");
    let mut out = Vec::new();
    export(&linked(Some(authority.clone())), &file, &mut out).unwrap();
    let written = fs::read_to_string(&file).unwrap();
    assert_eq!(written.matches("-----BEGIN ").count(), 1);
    assert!(written.starts_with("-----BEGIN CERTIFICATE-----\n"));
    assert!(!written.contains(TOKEN));
    let read = AuthorityCert::from_pem(written.as_bytes()).unwrap();
    assert_eq!(read, authority);
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains(&read.fingerprint().to_string()), "{out}");
    assert!(!out.contains(TOKEN));
}

#[test]
fn export_never_overwrites() {
    let config = linked(Some(TestAuthority::new("Test root").cert));
    let dir = TempDir::new().unwrap();
    let existing = dir.path().join("existing");
    fs::write(&existing, "kept").unwrap();
    let mut taken = vec![existing.clone()];
    #[cfg(unix)]
    {
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&existing, &link).unwrap();
        let dangling = dir.path().join("dangling");
        std::os::unix::fs::symlink(dir.path().join("absent"), &dangling).unwrap();
        taken.extend([link, dangling]);
    }
    for file in taken {
        let mut out = Vec::new();
        let result = export(&config, &file, &mut out);
        assert!(matches!(result, Err(CaError::Exists(_))), "{result:?}");
        assert!(out.is_empty());
    }
    assert_eq!(fs::read_to_string(&existing).unwrap(), "kept");
    assert!(!dir.path().join("absent").exists());
}

#[test]
fn export_without_an_authority_writes_nothing() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("authority.crt");
    for (config, message) in [
        (Config::default(), "not linked"),
        (linked(None), "stores no authority"),
    ] {
        let error = export(&config, &file, &mut Vec::new()).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        assert!(!file.exists());
    }
}

struct Device {
    r: Replica,
    memory: Arc<MemoryService>,
    sync: Arc<SyncService>,
    blobs: BlobStore,
}

fn service(
    r: &Replica,
    memory: &Arc<MemoryService>,
    blobs: &BlobStore,
    link: &CloudLink,
    timing: SyncTiming,
) -> Arc<SyncService> {
    let client = SyncClient::new(link).unwrap();
    sync_service_with(
        memory.clone(),
        r.storage.clone(),
        client,
        blobs.clone(),
        timing,
    )
}

async fn device(link: &CloudLink) -> Device {
    let r = Replica::open().await;
    let blobs = BlobStore::beside(&r.path);
    let storage: Arc<dyn Storage> = r.storage.clone();
    let memory = Arc::new(
        MemoryService::open(storage, Arc::new(SemanticService::off()))
            .await
            .unwrap()
            .with_blobs(blobs.clone()),
    );
    let sync = service(&r, &memory, &blobs, link, ms_timing());
    Device {
        r,
        memory,
        sync,
        blobs,
    }
}

impl Device {
    /// A change and a blob; returns the blob's hash.
    async fn write(&self, session: &str, name: &str) -> String {
        self.r
            .remember(json!({
                "text": format!("{name} came by."),
                "entities": [{"type": "Person", "name": name, "summary": "Flies kites."}]
            }))
            .await;
        let raw = format!(
            "{{\"type\":\"user\",\"message\":{{\"content\":\"Kite day with {name}\"}},\"timestamp\":\"2026-01-02T10:00:00.000Z\"}}\n"
        )
        .into_bytes();
        self.memory
            .capture(Captured {
                session_id: session.into(),
                project: Some("kites".into()),
                raw: raw.clone(),
            })
            .await
            .unwrap();
        hex_digest(&raw)
    }

    async fn cursor_and_pending(&self) -> (i64, u64) {
        let storage = &self.r.storage;
        (
            storage.pull_cursor().await.unwrap(),
            storage.pending_count().await.unwrap(),
        )
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn recovers_by_itself_when_the_right_certificate_returns() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let cloud_blobs = BlobStore::beside(&cloud.dir.join("h.db"));
    let trusted = TestAuthority::new("Test root");
    let foreign = TestAuthority::new("Other root");
    let front = spawn_front(&cloud, &foreign.server(&LOOPBACK_NAMES), None).await;

    let (id, token) = device_token(&cloud, "laptop").await;
    let plain = cloud_link(&cloud, id, &token);
    let mut a = device(&plain).await;
    a.write("session-one", "Ona Reed").await;
    a.sync.run_cycle(&CancellationToken::new()).await.unwrap();
    let (other_id, other_token) = device_token(&cloud, "phone").await;
    let b = device(&cloud_link(&cloud, other_id, &other_token)).await;
    let remote = b.write("session-two", "Teo Brandt").await;
    b.sync.run_cycle(&CancellationToken::new()).await.unwrap();
    let local = a.write("session-three", "Pia Lund").await;

    let https = CloudLink {
        url: format!("https://127.0.0.1:{}", front.addr.port()),
        authority: Some(trusted.cert.clone()),
        ..plain
    };
    a.sync = service(&a.r, &a.memory, &a.blobs, &https, ms_timing());
    let before = a.cursor_and_pending().await;
    assert!(before.0 > 0 && before.1 > 0, "{before:?}");

    let stop = CancellationToken::new();
    let running = a.sync.clone().spawn(stop.clone());
    wait_until("refused", || async {
        a.sync.status().await.unwrap().last_error.is_some()
    })
    .await;
    let first = a.sync.status().await.unwrap().last_error.unwrap();
    wait_until("retried", || async {
        let error = a.sync.status().await.unwrap().last_error.unwrap();
        error.at_ms > first.at_ms
    })
    .await;
    let status = a.sync.status().await.unwrap();
    assert_eq!(status.last_error.unwrap().kind, SyncErrorKind::Certificate);
    assert!(!status.halted);
    assert_eq!(status.blobs_missing, 0);
    assert_eq!(a.cursor_and_pending().await, before);
    assert!(a.blobs.has(&local).unwrap());
    assert!(!a.blobs.has(&remote).unwrap());
    assert!(!cloud_blobs.has(&local).unwrap());

    front.serve(&trusted.server(&LOOPBACK_NAMES));
    wait_until("recovered", || async {
        a.sync.status().await.unwrap().last_error.is_none()
            && a.cursor_and_pending().await.1 == 0
            && a.blobs.has(&remote).unwrap()
            && cloud_blobs.has(&local).unwrap()
    })
    .await;
    assert!(a.cursor_and_pending().await.0 > before.0);
    assert!(SyncTiming::default().backoff_cap.as_secs() <= 300);

    stop.cancel();
    let _ = running.await;
    cloud.shutdown.cancel();
}
