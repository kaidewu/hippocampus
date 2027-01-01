use std::cell::{Cell, RefCell};
use std::io::{self, Cursor, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener};
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use clap::Parser;
use hippocampus::cli::cloud::{Existing, LinkArgs, confirm_authority, link_over};
use hippocampus::cli::cloud_relink::{RelinkArgs, RelinkFailure, relink_over};
use hippocampus::cli::config::ConfigFile;
use hippocampus::cli::{Cli, CliError};
use hippocampus::domain::{
    AGENT_K_MARKER, AuthorityCert, CloudUrl, Fingerprint, TransportError, std_resolve,
};
use hippocampus::schemas::config::{CloudLink, Config};
use hippocampus::schemas::{LinkResponse, RememberInput, SyncErrorKind, SyncStatus};
use hippocampus::services::{MemoryService, SemanticService, ServerIdentity, SyncService};
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::sync::client::SyncClient;
use hippocampus::sync::first_contact::TrustSteps;
use hippocampus::sync::trust::CloudTrust;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;

use crate::common::certs::TestAuthority;
use crate::common::recorder::Recorder;
use crate::common::tls::{Front, snapshot, spawn_front};
use crate::common::{
    TestCloud, cloud_link, device_token, ms_timing, spawn_cloud, sync_service, sync_service_with,
    wait_until,
};
use crate::replica::Replica;
use crate::tls_serve::{Running, cloud};

const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const WRONG: &str = "INVENTED-WRONG-PASSWORD";

#[derive(Clone, Default)]
struct Shared(Rc<RefCell<Vec<u8>>>);

impl Shared {
    fn text(&self) -> String {
        String::from_utf8(self.0.borrow().clone()).unwrap()
    }
}

impl Write for Shared {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Ask {
    fingerprint: Option<Fingerprint>,
    /// `None`: unattended.
    answer: Option<bool>,
    public: Option<AuthorityCert>,
    password: String,
}

struct Done {
    result: Result<(), CliError>,
    passwords: usize,
    out: String,
}

impl Done {
    fn failure(&self) -> &RelinkFailure {
        match &self.result {
            Err(CliError::Relink(e)) => e,
            other => panic!("{other:?}"),
        }
    }

    fn message(&self) -> String {
        self.result.as_ref().unwrap_err().to_string()
    }
}

struct Rig {
    rt: Runtime,
    cloud: TestCloud,
    home: TempDir,
    _data: TempDir,
}

impl Rig {
    /// A device linked over plain HTTP.
    fn linked() -> Self {
        let rt = Runtime::new().unwrap();
        let data = TempDir::new().unwrap();
        let cloud = rt.block_on(spawn_cloud(data.path()));
        let rig = Self {
            rt,
            cloud,
            home: TempDir::new().unwrap(),
            _data: data,
        };
        let config = Config {
            db: Some(rig.db()),
            timezone: Some("Europe/Madrid".into()),
            ..Config::default()
        };
        rig.file().save(&config).unwrap();
        let args = LinkArgs {
            url: rig.http(),
            name: "laptop".into(),
            password_stdin: true,
            existing: None,
            fingerprint: None,
        };
        link_over(
            &rig.file(),
            &args,
            std_resolve,
            TrustSteps::unattended(),
            || Ok(rig.cloud.password.clone()),
            |_| Ok(Existing::Abort),
            false,
            &mut Vec::new(),
        )
        .unwrap();
        rig
    }

    fn file(&self) -> ConfigFile {
        ConfigFile::at(self.home.path().join("config.json"))
    }

    fn db(&self) -> std::path::PathBuf {
        self.home.path().join("local.db")
    }

    fn http(&self) -> String {
        format!("http://{}", self.cloud.addr)
    }

    fn link(&self) -> CloudLink {
        self.file().load().unwrap().unwrap().cloud.unwrap()
    }

    fn bytes(&self) -> Vec<u8> {
        std::fs::read(self.file().path()).unwrap()
    }

    fn settings(&self) -> Value {
        let mut value: Value = serde_json::from_slice(&self.bytes()).unwrap();
        value.as_object_mut().unwrap().remove("cloud");
        value
    }

    fn front(&self, identity: &ServerIdentity, authority: Option<&AuthorityCert>) -> Front {
        self.rt
            .block_on(spawn_front(&self.cloud, identity, authority.cloned()))
    }

    fn ask(&self) -> Ask {
        Ask {
            fingerprint: None,
            answer: Some(true),
            public: None,
            password: self.cloud.password.clone(),
        }
    }

    fn relink(&self, url: &str) -> Done {
        self.attempt(url, self.ask(), std_resolve, |_| {})
    }

    fn attempt<R>(&self, url: &str, ask: Ask, resolve: R, at_password: impl FnOnce(&str)) -> Done
    where
        R: Fn(&str, u16) -> io::Result<Vec<IpAddr>>,
    {
        let args = RelinkArgs {
            url: url.into(),
            password_stdin: false,
            fingerprint: ask.fingerprint,
        };
        let before = self.file().load().unwrap().unwrap().cloud;
        let (out, prompt) = (Shared::default(), Shared::default());
        let mut asked_on = prompt.clone();
        let mut confirm = |url: &CloudUrl, shown| {
            let line: &[u8] = if ask.answer == Some(true) {
                b"yes\n"
            } else {
                b"no\n"
            };
            confirm_authority(url, shown, Cursor::new(line), &mut asked_on)
        };
        let mut steps = TrustSteps::unattended();
        if let Some(root) = &ask.public {
            steps.public = CloudTrust::only(root);
        }
        if ask.answer.is_some() {
            steps.confirm = Some(&mut confirm);
        }
        let mut passwords = 0;
        let mut writer = out.clone();
        let result = relink_over(
            &self.file(),
            &args,
            resolve,
            steps,
            || {
                passwords += 1;
                at_password(&out.text());
                Ok(ask.password.clone())
            },
            &mut writer,
        );
        let mut shown = out.text() + &prompt.text();
        if let Err(e) = &result {
            shown.push_str(&format!("{e} {e:?}"));
        }
        let after = self.file().load().unwrap().unwrap().cloud;
        for secret in before.iter().chain(&after).map(|l| &l.token) {
            assert!(!shown.contains(secret));
        }
        assert!(!shown.contains(&ask.password));
        Done {
            result,
            passwords,
            out: out.text(),
        }
    }

    fn accepted(&self, link: &CloudLink) -> bool {
        SyncClient::new(link)
            .unwrap()
            .marker(AGENT_K_MARKER)
            .is_ok()
    }

    fn active_tokens(&self) -> usize {
        let rows = self.rt.block_on(self.cloud.store.list_tokens()).unwrap();
        rows.iter().filter(|r| r.revoked_at.is_none()).count()
    }

    /// Device id, cursor and pending changes.
    fn local_state(&self) -> (String, i64, u64) {
        self.rt.block_on(async {
            let storage = SqliteStorage::open(&self.db()).await.unwrap();
            let state = (
                storage.device_id().to_owned(),
                storage.pull_cursor().await.unwrap(),
                storage.pending_count().await.unwrap(),
            );
            storage.close().await;
            state
        })
    }

    fn remember(&self, text: &str) {
        self.rt.block_on(async {
            let storage = Arc::new(SqliteStorage::open(&self.db()).await.unwrap());
            let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
                .await
                .unwrap();
            let input: RememberInput = serde_json::from_value(json!({
                "text": text,
                "entities": [{"type": "Person", "name": "Basil Keeper", "summary": "Invented."}]
            }))
            .unwrap();
            memory.remember(input, "test").await.unwrap();
            drop(memory);
            storage.close().await;
        });
    }

    fn sync(&self) {
        let client = SyncClient::new(&self.link()).unwrap();
        self.rt.block_on(async {
            let storage = Arc::new(SqliteStorage::open(&self.db()).await.unwrap());
            let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
                .await
                .unwrap();
            let sync = sync_service_with(
                Arc::new(memory),
                storage.clone(),
                client,
                BlobStore::beside(&self.db()),
                ms_timing(),
            );
            sync.run_cycle(&CancellationToken::new()).await.unwrap();
        });
    }
}

impl Rig {
    /// The sync service over the device's database, configured as `serve` would start it.
    async fn service(&self) -> (Arc<SqliteStorage>, Arc<SyncService>) {
        let storage = Arc::new(SqliteStorage::open(&self.db()).await.unwrap());
        let memory = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
            .await
            .unwrap();
        let sync = sync_service_with(
            Arc::new(memory),
            storage.clone(),
            SyncClient::new(&self.link()).unwrap(),
            BlobStore::beside(&self.db()),
            ms_timing(),
        );
        (storage, sync)
    }

    /// Starts the service, waits for `done` and stops it.
    fn serve_until(&self, what: &str, done: impl Fn(&SyncStatus) -> bool) -> SyncStatus {
        self.rt.block_on(async {
            let (storage, sync) = self.service().await;
            let stop = CancellationToken::new();
            let handle = sync.clone().spawn(stop.clone());
            wait_until(what, || async { done(&sync.status().await.unwrap()) }).await;
            let status = sync.status().await.unwrap();
            stop.cancel();
            handle.await.unwrap();
            drop(sync);
            storage.close().await;
            status
        })
    }

    fn cloud_head(&self) -> i64 {
        self.rt.block_on(self.cloud.storage.changes_head()).unwrap()
    }
}

#[test]
fn a_revoked_device_syncs_again_after_relink() {
    let rig = Rig::linked();
    rig.remember("Basil Keeper waters the ferns.");
    let revoked = rig.link().token_id;
    rig.rt.block_on(rig.cloud.auth.revoke(revoked)).unwrap();

    let halted = rig.serve_until("halted", |s| s.halted);
    assert_eq!(halted.last_error.unwrap().kind, SyncErrorKind::Unauthorized);
    assert_eq!(rig.cloud_head(), 0);

    rig.relink(&rig.http()).result.unwrap();

    let synced = rig.serve_until("synced", |s| s.last_success_ms.is_some() && s.pending == 0);
    assert!(!synced.halted);
    assert!(rig.cloud_head() > 0);
}

#[test]
fn an_interrupted_bootstrap_resumes_after_relink() {
    let rig = Rig::linked();
    rig.rt.block_on(async {
        let (id, token) = device_token(&rig.cloud, "desk").await;
        let other = Replica::open().await;
        // More changes than one page holds.
        for i in 0..200 {
            other
                .remember(json!({
                    "text": format!("Visitor {i} stopped by for tea."),
                    "entities": [{
                        "type": "Person",
                        "name": format!("Invented Visitor {i}"),
                        "summary": format!("Invented guest number {i}.")
                    }]
                }))
                .await;
        }
        let client = SyncClient::new(&cloud_link(&rig.cloud, id, &token)).unwrap();
        sync_service(
            other.memory.clone(),
            other.storage.clone(),
            client,
            ms_timing(),
        )
        .run_cycle(&CancellationToken::new())
        .await
        .unwrap();

        let (storage, sync) = rig.service().await;
        let cancel = CancellationToken::new();
        let trip = cancel.clone();
        sync.bootstrap(&cancel, &mut |_| trip.cancel())
            .await
            .unwrap();
        drop(sync);
        storage.close().await;
    });
    let (_, cursor, _) = rig.local_state();
    let head = rig.cloud_head();
    assert!(0 < cursor && cursor < head, "cursor {cursor} head {head}");

    rig.relink(&rig.http()).result.unwrap();
    assert_eq!(rig.local_state().1, cursor);

    rig.serve_until("resumed", |s| s.last_success_ms.is_some());
    assert_eq!(rig.local_state().1, head);
    rig.rt.block_on(async {
        let storage = SqliteStorage::open(&rig.db()).await.unwrap();
        let local = storage.changes_after(0, 100_000).await.unwrap().len();
        let remote = rig.cloud.storage.changes_after(0, 100_000).await.unwrap();
        assert_eq!(local, remote.len());
        storage.close().await;
    });
}

/// A device command in `home`, fed `input`; its success and everything it printed.
fn device(home: &Path, args: &[&str], input: &str) -> (bool, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_hippocampus"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("share"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let shown = [output.stdout, output.stderr].concat();
    (
        output.status.success(),
        String::from_utf8_lossy(&shown).into_owned(),
    )
}

fn device_link(home: &Path) -> CloudLink {
    let (_, config) = snapshot(home)
        .into_iter()
        .find(|(name, _)| name.ends_with("config.json"))
        .unwrap();
    let config: Config = serde_json::from_slice(&config).unwrap();
    config.cloud.unwrap()
}

#[test]
fn relink_from_http_to_https_with_the_real_binaries() {
    const PASSWORD: &str = "INVENTEDPASSWORD0123456789";
    let dir = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let password_file = dir.path().join("admin-password");
    std::fs::write(&password_file, PASSWORD).unwrap();
    let start = |tls: &[&str], stdout: &str| {
        let mut flags = vec!["--admin-password-file", password_file.to_str().unwrap()];
        flags.extend(tls);
        let mut command = cloud(dir.path(), "127.0.0.1:0", &flags, &[]);
        command.stdout(std::fs::File::create(dir.path().join(stdout)).unwrap());
        Running::start(command)
    };
    let input = format!("{PASSWORD}\n");

    let service = start(&[], "stdout-http");
    let url = format!("http://{}", service.addr);
    let link = ["cloud", "link", &url, "--password-stdin"];
    let (linked, link_shown) = device(home.path(), &link, &input);
    assert!(linked, "{link_shown}");
    let old = device_link(home.path());
    let http_log = service.log();
    service.stop();

    let service = start(&["--tls", "--tls-host", "127.0.0.1"], "stdout-https");
    let log = service.log();
    let line = log.lines().find(|l| l.contains("tls on")).unwrap();
    let fingerprint = line.split_once("fingerprint=").unwrap().1;
    let fingerprint = fingerprint.split_whitespace().next().unwrap();
    let url = format!("https://{}", service.addr);
    let relink = [
        "cloud",
        "relink",
        &url,
        "--password-stdin",
        "--fingerprint",
        fingerprint,
    ];
    let (moved, relink_shown) = device(home.path(), &relink, &input);
    assert!(moved, "{relink_shown}");
    let new = device_link(home.path());
    assert_eq!(new.url, url);
    assert!(new.authority.is_some());
    assert_ne!(new.token, old.token);
    // The log is collected by another thread.
    let issued = new.token_id.to_string();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !service.log().contains(&issued) {
        assert!(Instant::now() < deadline, "{}", service.log());
        std::thread::sleep(Duration::from_millis(20));
    }
    let https_log = service.log();
    service.stop();

    let all = [
        http_log,
        https_log,
        std::fs::read_to_string(dir.path().join("stdout-http")).unwrap(),
        std::fs::read_to_string(dir.path().join("stdout-https")).unwrap(),
        link_shown,
        relink_shown,
    ]
    .concat();
    for secret in [PASSWORD, &old.token, &new.token] {
        assert!(!all.contains(secret));
    }
}

fn https(addr: SocketAddr) -> String {
    format!("https://127.0.0.1:{}", addr.port())
}

#[test]
fn moves_between_addresses_authorities_and_schemes() {
    let rig = Rig::linked();
    let first = TestAuthority::new("Invented root one");
    let second = TestAuthority::new("Invented root two");
    let public = TestAuthority::new("Invented public root");
    let settings = rig.settings();
    let moved = |url: &str, ask: Ask, authority: Option<&AuthorityCert>| {
        let old = rig.link();
        let done = rig.attempt(url, ask, std_resolve, |_| {});
        done.result.as_ref().unwrap();
        assert!(done.out.contains("start the service"), "{}", done.out);
        assert!(!done.out.contains("bootstrap"), "{}", done.out);
        let new = rig.link();
        assert_eq!(new.url, url);
        assert_ne!(new.token, old.token);
        assert_ne!(new.token_id, old.token_id);
        assert_eq!(new.authority.as_ref(), authority);
        assert_eq!(rig.settings(), settings);
        assert_eq!(rig.active_tokens(), 1);
        done
    };
    let names = ["127.0.0.1"];
    let front = rig.front(&first.server(&names), Some(&first.cert));
    moved(&https(front.addr), rig.ask(), Some(&first.cert));

    let front = rig.front(&first.server(&names), Some(&first.cert));
    let unattended = Ask {
        fingerprint: Some(first.cert.fingerprint()),
        answer: None,
        ..rig.ask()
    };
    moved(&https(front.addr), unattended, Some(&first.cert));

    let front = rig.front(&second.server(&names), Some(&second.cert));
    moved(&https(front.addr), rig.ask(), Some(&second.cert));

    let front = rig.front(&public.server(&names), None);
    let trusting = Ask {
        public: Some(public.cert.clone()),
        ..rig.ask()
    };
    moved(&https(front.addr), trusting, None);
    assert!(rig.link().url.starts_with("https://"));

    let mut warned = false;
    let done = rig.attempt(&rig.http(), rig.ask(), std_resolve, |out| {
        warned = out.contains("travel in clear");
    });
    done.result.unwrap();
    assert!(warned);
    assert!(rig.link().authority.is_none());
    assert_eq!(rig.settings(), settings);
    assert!(rig.accepted(&rig.link()));
}

#[test]
fn local_data_stays_and_pending_changes_arrive_once() {
    let rig = Rig::linked();
    rig.remember("Planted basil by the fence.");
    let blobs = rig.home.path().join("blobs");
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::write(blobs.join("aa"), b"invented blob bytes").unwrap();
    let state = rig.local_state();
    assert!(state.2 > 0);
    let files = snapshot(&blobs);
    let head = rig.rt.block_on(rig.cloud.storage.changes_head()).unwrap();
    let authority = TestAuthority::new("Invented root");
    let front = rig.front(&authority.server(&["127.0.0.1"]), Some(&authority.cert));

    rig.relink(&https(front.addr)).result.unwrap();

    assert_eq!(rig.local_state(), state);
    assert_eq!(snapshot(&blobs), files);
    rig.sync();
    rig.sync();
    let after = rig.rt.block_on(rig.cloud.storage.changes_head()).unwrap();
    assert_eq!(after - head, state.2 as i64);
    assert_eq!(rig.local_state().2, 0);
}

#[test]
fn an_unverified_server_gets_no_secret() {
    let rig = Rig::linked();
    let old = rig.link();
    let before = rig.bytes();
    let real = TestAuthority::new("Invented root");
    let stranger = TestAuthority::new("Another root");
    let other = Some(stranger.cert.fingerprint());
    let good = real.server(&["127.0.0.1"]);
    let cases = [
        (stranger.server(&["127.0.0.1"]), None, Some(true)),
        (real.server(&["other.lan"]), None, Some(true)),
        (good, other, None),
        (real.server(&["127.0.0.1"]), None, Some(false)),
        (real.server(&["127.0.0.1"]), None, None),
    ];
    for (identity, fingerprint, answer) in cases {
        let recorder = rig.rt.block_on(Recorder::offering(
            LOCALHOST,
            &identity,
            200,
            real.cert.der(),
        ));
        let ask = Ask {
            fingerprint,
            answer,
            ..rig.ask()
        };
        let done = rig.attempt(&https(recorder.addr), ask, std_resolve, |_| {});
        assert_eq!(done.passwords, 0);
        if answer == Some(false) {
            done.result.unwrap();
            assert!(done.out.contains("relink aborted; nothing changed"));
        } else {
            assert!(matches!(done.result, Err(CliError::Trust(_))));
        }
        for request in recorder.seen().requests {
            assert!(request.starts_with("GET /v1/authority "), "{request}");
            assert!(!request.contains(&old.token));
            assert!(!request.contains(&rig.cloud.password));
        }
        assert_eq!(rig.bytes(), before);
    }
}

#[derive(Clone, Copy)]
enum Fault {
    Drop,
    Cut,
    SwapToken,
    /// Answers this status; `true` after the cloud has done the work.
    Status(u16, bool),
}

/// One request, answered badly after reading everything the cloud says.
fn relay(cloud: SocketAddr, fault: Fault) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind((LOCALHOST, 0)).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(AtomicUsize::new(0));
    let count = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let body = read_body(&mut stream);
            count.fetch_add(1, Ordering::SeqCst);
            let forward = !matches!(fault, Fault::Status(_, false));
            let answer = forward.then(|| {
                let mut response = CloudTrust::public()
                    .agent(None, std::time::Duration::from_secs(15))
                    .post(format!("http://{cloud}/v1/relink"))
                    .header("Content-Type", "application/json")
                    .send(body.as_str())
                    .unwrap();
                assert_eq!(response.status().as_u16(), 200);
                response.body_mut().read_to_string().unwrap()
            });
            let (status, length, sent) = match (fault, answer) {
                (Fault::Drop, _) => continue,
                (Fault::Cut, Some(a)) => (200, a.len(), a[..a.len() / 2].to_owned()),
                (Fault::SwapToken, Some(a)) => {
                    let mut issued: LinkResponse = serde_json::from_str(&a).unwrap();
                    issued.token = "not-a-token".into();
                    let a = serde_json::to_string(&issued).unwrap();
                    (200, a.len(), a)
                }
                (Fault::Status(status, _), _) => (status, 0, String::new()),
                _ => unreachable!(),
            };
            let head = format!(
                "HTTP/1.1 {status} Answer\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            stream.write_all((head + &sent).as_bytes()).unwrap();
        }
    });
    (url, seen)
}

fn read_body(stream: &mut impl Read) -> String {
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream.read(&mut chunk).unwrap();
        assert!(n > 0);
        data.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&data);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let head = head.to_ascii_lowercase();
        let length: usize = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .map_or(0, |v| v.trim().parse().unwrap());
        if body.len() >= length {
            return body.to_owned();
        }
    }
}

#[test]
fn a_lost_or_bad_answer_says_so_and_a_second_run_finishes() {
    let faults = [
        Fault::Drop,
        Fault::Cut,
        Fault::SwapToken,
        Fault::Status(500, true),
        Fault::Status(302, true),
    ];
    for fault in faults {
        let rig = Rig::linked();
        let before = rig.bytes();
        let (url, seen) = relay(rig.cloud.addr, fault);
        let done = rig.relink(&url);
        assert!(matches!(done.failure(), RelinkFailure::Uncertain(_)));
        assert!(done.message().contains("run the same command again"));
        assert_eq!(seen.load(Ordering::SeqCst), 1);
        assert_eq!(rig.bytes(), before);
        assert!(!rig.accepted(&rig.link()));
        rig.relink(&rig.http()).result.unwrap();
        assert_eq!(rig.active_tokens(), 1);
        assert!(rig.accepted(&rig.link()));
    }
}

#[test]
fn a_failed_save_keeps_the_old_file() {
    let rig = Rig::linked();
    let before = rig.bytes();
    let blocker = rig.home.path().join("config.json.tmp");
    std::fs::create_dir(&blocker).unwrap();
    let done = rig.relink(&rig.http());
    assert!(matches!(done.failure(), RelinkFailure::Uncertain(_)));
    assert_eq!(rig.bytes(), before);
    std::fs::remove_dir(&blocker).unwrap();
    rig.relink(&rig.http()).result.unwrap();
    assert_eq!(rig.active_tokens(), 1);
    assert!(rig.accepted(&rig.link()));
}

#[test]
fn definite_refusals_change_nothing() {
    let rig = Rig::linked();
    let old = rig.link();
    let before = rig.bytes();
    let unchanged = || {
        assert_eq!(rig.bytes(), before);
        assert!(rig.accepted(&old));
    };

    let data = TempDir::new().unwrap();
    let other = rig.rt.block_on(spawn_cloud(data.path()));
    let ask = Ask {
        password: other.password.clone(),
        ..rig.ask()
    };
    let done = rig.attempt(&format!("http://{}", other.addr), ask, std_resolve, |_| {});
    assert!(matches!(done.failure(), RelinkFailure::UnknownToken));
    assert_eq!(rig.rt.block_on(other.storage.changes_head()).unwrap(), 0);
    unchanged();

    let ask = Ask {
        password: WRONG.into(),
        ..rig.ask()
    };
    let done = rig.attempt(&rig.http(), ask, std_resolve, |_| {});
    assert_eq!(done.message(), "wrong admin password");
    unchanged();

    let (url, _) = relay(rig.cloud.addr, Fault::Status(400, false));
    assert!(matches!(
        rig.relink(&url).failure(),
        RelinkFailure::Refused(400)
    ));
    unchanged();

    // The positive control: only the POST to a verified server carries the secrets.
    let authority = TestAuthority::new("Invented root");
    let recorder = rig.rt.block_on(Recorder::offering(
        LOCALHOST,
        &authority.server(&["127.0.0.1"]),
        200,
        authority.cert.der(),
    ));
    let done = rig.relink(&https(recorder.addr));
    assert!(matches!(done.failure(), RelinkFailure::OldCloud));
    assert!(done.message().contains("v1.4.0"));
    let requests = recorder.seen().requests;
    let post = requests.last().unwrap();
    assert!(post.starts_with("POST /v1/relink "), "{post}");
    assert!(post.contains(&old.token) && post.contains(&rig.cloud.password));
    unchanged();

    rig.rt.block_on(async {
        for _ in 0..10 {
            let _ = rig.cloud.auth.link(WRONG, "x").await;
        }
    });
    let done = rig.relink(&rig.http());
    assert!(done.message().starts_with("too many attempts"));
    unchanged();
}

#[test]
fn a_running_service_stops_it_before_any_request() {
    let rig = Rig::linked();
    let before = rig.bytes();
    let authority = TestAuthority::new("Invented root");
    let recorder = rig.rt.block_on(Recorder::spawn(
        LOCALHOST,
        &authority.server(&["127.0.0.1"]),
    ));
    let held = rig.rt.block_on(SqliteStorage::open(&rig.db())).unwrap();
    let done = rig.relink(&https(recorder.addr));
    assert!(matches!(done.result, Err(CliError::ServiceRunning)));
    assert_eq!(done.passwords, 0);
    assert_eq!(recorder.seen().connections, 0);
    assert_eq!(rig.bytes(), before);
    drop(held);
}

#[test]
fn the_database_stays_locked_during_the_question() {
    let rig = Rig::linked();
    let mut locked = false;
    let done = rig.attempt(&rig.http(), rig.ask(), std_resolve, |_| {
        let rt = Runtime::new().unwrap();
        locked = rt.block_on(SqliteStorage::open(&rig.db())).is_err();
    });
    done.result.unwrap();
    assert!(locked);
}

#[test]
fn not_linked_or_without_a_database_creates_nothing() {
    let rig = Rig::linked();
    std::fs::remove_file(rig.db()).unwrap();
    let before = rig.bytes();
    let done = rig.relink(&rig.http());
    assert!(matches!(done.failure(), RelinkFailure::NoDatabase(_)));
    assert_eq!(done.passwords, 0);
    assert!(!rig.db().exists());
    assert_eq!(rig.bytes(), before);

    let mut config = rig.file().load().unwrap().unwrap();
    config.cloud = None;
    rig.file().save(&config).unwrap();
    let args = RelinkArgs {
        url: rig.http(),
        password_stdin: true,
        fingerprint: None,
    };
    let err = relink_over(
        &rig.file(),
        &args,
        std_resolve,
        TrustSteps::unattended(),
        || panic!("asked"),
        &mut Vec::new(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("hippocampus cloud link"), "{err}");
    assert!(!rig.db().exists());
}

#[test]
fn public_http_is_refused_before_and_after_the_question() {
    let rig = Rig::linked();
    let before = rig.bytes();
    let public = Cell::new(true);
    let resolve = |_: &str, _: u16| {
        let ip = if public.get() { "8.8.8.8" } else { "127.0.0.1" };
        Ok(vec![ip.parse().unwrap()])
    };
    let url = format!("http://cloud.test:{}", rig.cloud.addr.port());
    let done = rig.attempt(&url, rig.ask(), resolve, |_| {});
    assert!(matches!(
        done.result,
        Err(CliError::Refused(TransportError::Public(_)))
    ));
    assert_eq!(done.passwords, 0);

    public.set(false);
    let done = rig.attempt(&url, rig.ask(), resolve, |_| public.set(true));
    assert!(matches!(
        done.result,
        Err(CliError::Refused(TransportError::Public(_)))
    ));
    assert_eq!(done.passwords, 1);
    assert_eq!(rig.bytes(), before);
    assert!(rig.accepted(&rig.link()));
}

#[test]
fn argv_has_no_password_flag() {
    let base = ["hippocampus", "cloud", "relink", "https://10.0.0.5:7474"];
    assert!(Cli::try_parse_from(base.iter().chain(&["--password", "x"])).is_err());
    assert!(Cli::try_parse_from(base.iter().chain(&["--password-stdin"])).is_ok());
}
