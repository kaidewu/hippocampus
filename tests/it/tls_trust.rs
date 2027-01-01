use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hippocampus::api::auth::Access;
use hippocampus::cli::config::{ConfigError, ConfigFile};
use hippocampus::cli::doctor::disk::Encryption;
use hippocampus::cli::doctor::run_with;
use hippocampus::cli::sync::render_status;
use hippocampus::cli::tui::panels::sync_lines;
use hippocampus::domain::AuthorityCert;
use hippocampus::schemas::config::{CloudLink, Config, LocalConfig};
use hippocampus::schemas::{PushRequest, SyncErrorKind, WIRE_V};
use hippocampus::services::ServerIdentity;
use hippocampus::sync::client::{SyncClient, SyncError};
use tempfile::TempDir;
use tokio::net::TcpListener;
use uuid::Uuid;

use crate::common::certs::{LOOPBACK_NAMES, TestAuthority};
use crate::common::recorder::Recorder;
use crate::common::spawn_linked_local;

const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn token() -> String {
    format!("hpd_{}", "a".repeat(64))
}

fn link(url: String, authority: Option<AuthorityCert>) -> CloudLink {
    CloudLink {
        url,
        token: token(),
        token_id: Uuid::from_u128(1),
        authority,
    }
}

fn https(host: &str, addr: SocketAddr, authority: &AuthorityCert) -> CloudLink {
    link(
        format!("https://{host}:{}", addr.port()),
        Some(authority.clone()),
    )
}

/// The six requests a device makes, each on its own thread.
async fn six_methods(link: CloudLink) -> Vec<SyncError> {
    let dir = TempDir::new().unwrap();
    let blob = dir.path().join("blob");
    fs::write(&blob, b"invented bytes").unwrap();
    let client = Arc::new(SyncClient::new(&link).unwrap());
    let sha = "0".repeat(64);
    type Call = Box<dyn FnOnce(&SyncClient) -> Result<(), SyncError> + Send>;
    let calls: Vec<Call> = vec![
        Box::new(|c| {
            let changes = Vec::new();
            c.push(&PushRequest { v: WIRE_V, changes }).map(drop)
        }),
        Box::new(|c| c.pull(0).map(drop)),
        Box::new(|c| c.marker("marker").map(drop)),
        Box::new({
            let sha = sha.clone();
            move |c| c.blobs_missing(&[sha]).map(drop)
        }),
        Box::new({
            let sha = sha.clone();
            move |c| c.put_blob(&sha, &blob).map(drop)
        }),
        Box::new(move |c| c.get_blob(&sha).map(drop)),
    ];
    let mut running = Vec::new();
    for call in calls {
        let client = client.clone();
        running.push(tokio::task::spawn_blocking(move || call(&client)));
    }
    let mut errors = Vec::new();
    for task in running {
        errors.extend(task.await.unwrap().err());
    }
    errors
}

#[tokio::test(flavor = "multi_thread")]
async fn right_authority_sees_the_token_from_every_method() {
    let authority = TestAuthority::new("Test root");
    let identity = authority.server(&LOOPBACK_NAMES);
    let v6 = IpAddr::V6(Ipv6Addr::LOCALHOST);
    for (bind, host) in [
        (LOCALHOST, "127.0.0.1"),
        (v6, "[::1]"),
        (LOCALHOST, "localhost"),
    ] {
        let recorder = Recorder::spawn(bind, &identity).await;
        let errors = six_methods(https(host, recorder.addr, &authority.cert)).await;
        assert!(
            !errors.iter().any(|e| matches!(e, SyncError::Certificate)),
            "{host}: {errors:?}"
        );
        let requests = recorder.seen().requests;
        assert_eq!(requests.len(), 6, "{host}");
        let bearer = format!("bearer {}", token());
        assert!(
            requests
                .iter()
                .all(|r| r.to_ascii_lowercase().contains(&bearer)),
            "{host}"
        );
    }
}

async fn assert_refused(identity: ServerIdentity, trusted: &AuthorityCert) {
    let recorder = Recorder::spawn(LOCALHOST, &identity).await;
    let errors = six_methods(https("127.0.0.1", recorder.addr, trusted)).await;
    assert_eq!(errors.len(), 6);
    for error in &errors {
        assert!(matches!(error, SyncError::Certificate), "{error:?}");
        assert_eq!(error.kind(), SyncErrorKind::Certificate);
        assert!(!format!("{error} {error:?}").contains(&token()));
    }
    let seen = recorder.seen();
    assert_eq!(seen.connections, 6);
    assert_eq!(seen.first_bytes, [0x16; 6]);
    assert!(seen.requests.is_empty(), "{:?}", seen.requests);
}

#[tokio::test(flavor = "multi_thread")]
async fn foreign_authority_receives_nothing() {
    let trusted = TestAuthority::new("Test root");
    for name in ["Other root", "Test root"] {
        let foreign = TestAuthority::new(name);
        assert_refused(foreign.server(&LOOPBACK_NAMES), &trusted.cert).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_host_or_an_expired_certificate_receives_nothing() {
    let authority = TestAuthority::new("Test root");
    assert_refused(authority.server(&["other.lan"]), &authority.cert).await;
    let expired = authority.expired_server(&LOOPBACK_NAMES);
    assert_refused(expired, &authority.cert).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_authority_is_unknown_to_the_public_roots() {
    let authority = TestAuthority::new("Test root");
    let recorder = Recorder::spawn(LOCALHOST, &authority.server(&LOOPBACK_NAMES)).await;
    let url = format!("https://127.0.0.1:{}", recorder.addr.port());
    let errors = six_methods(link(url, None)).await;
    assert!(errors.iter().all(|e| matches!(e, SyncError::Certificate)));
    assert!(recorder.seen().requests.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn network_faults_stay_unreachable() {
    let authority = TestAuthority::new("Test root");
    let refused = {
        let listener = TcpListener::bind((LOCALHOST, 0)).await.unwrap();
        listener.local_addr().unwrap()
    };
    let silent = TcpListener::bind((LOCALHOST, 0)).await.unwrap();
    let plain = TcpListener::bind((LOCALHOST, 0)).await.unwrap();
    let plain_addr = plain.local_addr().unwrap();
    tokio::spawn(async move {
        use tokio::io::AsyncWriteExt;
        loop {
            let (mut stream, _) = plain.accept().await.unwrap();
            let _ = stream
                .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                .await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    for addr in [refused, silent.local_addr().unwrap(), plain_addr] {
        let errors = six_methods(https("127.0.0.1", addr, &authority.cert)).await;
        assert_eq!(errors.len(), 6);
        for error in errors {
            assert!(
                matches!(error, SyncError::Unreachable { status: None }),
                "{error:?}"
            );
        }
    }
}

fn stored(cloud: serde_json::Value) -> (TempDir, ConfigFile) {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("config.json");
    fs::write(&path, serde_json::json!({ "cloud": cloud }).to_string()).unwrap();
    (dir, ConfigFile::at(path))
}

fn cloud_json(url: &str) -> serde_json::Value {
    serde_json::json!({ "url": url, "token": token(), "token_id": Uuid::nil() })
}

#[test]
fn stored_authority_round_trips_and_is_absent_without_one() {
    let without = link("https://cloud.lan".into(), None);
    let json = serde_json::to_value(&without).unwrap();
    let keys: Vec<&String> = json.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["token", "token_id", "url"]);

    let authority = TestAuthority::new("Test root").cert;
    let with = link("https://cloud.lan".into(), Some(authority));
    let dir = TempDir::new().unwrap();
    let file = ConfigFile::at(dir.path().join("config.json"));
    let config = Config {
        cloud: Some(with),
        ..Config::default()
    };
    file.save(&config).unwrap();
    assert_eq!(file.load().unwrap(), Some(config));
}

#[test]
fn damaged_stored_authority_fails_the_load_naming_the_field() {
    let pem = TestAuthority::new("Test root").cert.to_pem();
    let damaged = [
        serde_json::json!(""),
        serde_json::json!(null),
        serde_json::json!(7),
        serde_json::json!("garbage"),
        serde_json::json!(pem.replacen('M', "!", 1)),
        serde_json::json!(format!("{pem}{pem}")),
    ];
    for authority in damaged {
        let mut cloud = cloud_json("https://cloud.lan");
        cloud["authority"] = authority.clone();
        let (_dir, file) = stored(cloud);
        let Err(ConfigError::Parse { source, .. }) = file.load() else {
            panic!("loaded {authority}");
        };
        assert!(
            source.to_string().starts_with("cloud.authority"),
            "{source}"
        );
    }
}

#[test]
fn authority_with_http_fails_on_load_and_save() {
    let authority = TestAuthority::new("Test root").cert;
    let mut cloud = cloud_json("http://10.0.0.5:7474");
    cloud["authority"] = authority.to_pem().into();
    let (dir, file) = stored(cloud);
    assert!(matches!(file.load(), Err(ConfigError::AuthorityWithoutTls)));
    let target = dir.path().join("other.json");
    let config = Config {
        cloud: Some(link("http://10.0.0.5:7474".into(), Some(authority))),
        ..Config::default()
    };
    assert!(matches!(
        ConfigFile::at(&target).save(&config),
        Err(ConfigError::AuthorityWithoutTls)
    ));
    assert!(!Path::new(&target).exists());
}

fn assert_advice(text: &str) {
    let away = text.find("Away from home").expect(text);
    let home = text.find("At home, compare the fingerprint").expect(text);
    let repair = text.find("hippocampus cloud relink <url>").expect(text);
    assert!(away < home && home < repair, "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_certificate_advises_and_does_not_halt() {
    let trusted = TestAuthority::new("Test root");
    let foreign = TestAuthority::new("Other root");
    let recorder = Recorder::spawn(LOCALHOST, &foreign.server(&LOOPBACK_NAMES)).await;
    let dir = TempDir::new().unwrap();
    let cloud = https("127.0.0.1", recorder.addr, &trusted.cert);
    let local = spawn_linked_local(dir.path(), Access::loopback, &cloud).await;

    let answer = local.sync.now().await.unwrap();
    assert_eq!(answer.error.unwrap().kind, SyncErrorKind::Certificate);
    let status = answer.status;
    assert!(!status.halted);
    assert!(status.next_attempt_ms.is_some());
    assert_eq!(status.cursor, 0);
    assert!(recorder.seen().requests.is_empty());
    let wire = serde_json::to_string(&status).unwrap();
    assert!(wire.contains(r#""kind":"certificate""#), "{wire}");

    let shown = render_status(&status, 0);
    assert!(shown.contains("last error  certificate"), "{shown}");
    assert_advice(&shown);
    let tui = sync_lines(&status, false);
    assert!(tui.iter().all(|line| line.chars().count() <= 78), "{tui:?}");
    assert_advice(&tui.join("\n"));

    let config = Config {
        db: Some(dir.path().join("h.db")),
        model_dir: Some(dir.path().join("model")),
        local: LocalConfig {
            addr: local.service.addr,
            ..LocalConfig::default()
        },
        ..Config::default()
    };
    let doctor = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        let _ = run_with(&config, |_| Encryption::On, &mut out);
        String::from_utf8(out).unwrap()
    })
    .await
    .unwrap();
    assert!(
        doctor.contains("last sync failed (certificate)"),
        "{doctor}"
    );
    assert_advice(&doctor);
    local.service.shutdown.cancel();
}

#[test]
fn other_error_kinds_have_no_advice() {
    use SyncErrorKind::*;
    for kind in [
        Transport,
        Unreachable,
        Unauthorized,
        Rejected,
        TooLarge,
        Unsupported,
        Protocol,
        Apply,
        Storage,
    ] {
        assert!(kind.advice().is_empty(), "{kind:?}");
    }
}
