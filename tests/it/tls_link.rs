use std::io::{self, Cursor, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use hippocampus::cli::CliError;
use hippocampus::cli::cloud::{Existing, LinkArgs, confirm_authority, link_over};
use hippocampus::cli::config::ConfigFile;
use hippocampus::domain::{AuthorityCert, CloudUrl, Fingerprint, std_resolve};
use hippocampus::schemas::config::{CloudLink, Config};
use hippocampus::services::{CertificateAuthority, ServerIdentity};
use hippocampus::sync::first_contact::{TrustError, TrustSteps};
use hippocampus::sync::trust::CloudTrust;
use tempfile::TempDir;
use time::OffsetDateTime;
use tokio::runtime::Runtime;

use crate::common::certs::{LOOPBACK_NAMES, TestAuthority};
use crate::common::recorder::Recorder;
use crate::common::tls::{hosts, spawn_front};
use crate::common::{TestCloud, spawn_cloud};

const LOCALHOST: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const PASSWORD: &str = "INVENTED-PASSWORD-0001";

#[derive(Clone, Copy)]
enum Answer {
    Yes,
    No,
    Unattended,
}

struct Attempt {
    result: Result<(), CliError>,
    questions: usize,
    passwords: usize,
    /// Everything a person would read: output, prompt and error.
    shown: String,
}

impl Attempt {
    fn error(&self) -> &TrustError {
        match &self.result {
            Err(CliError::Trust(e)) => e,
            other => panic!("{other:?}"),
        }
    }
}

struct Home(TempDir);

impl Home {
    /// The database sits in a directory that only a link creates.
    fn new() -> Self {
        let home = Self(TempDir::new().unwrap());
        let config = Config {
            db: Some(home.0.path().join("data/local.db")),
            ..Config::default()
        };
        home.file().save(&config).unwrap();
        home
    }

    fn file(&self) -> ConfigFile {
        ConfigFile::at(self.0.path().join("config.json"))
    }

    fn link(&self) -> Option<CloudLink> {
        self.file().load().unwrap().unwrap().cloud
    }

    fn assert_untouched(&self) {
        assert!(!self.0.path().join("data").exists());
        assert!(self.link().is_none());
    }

    fn attempt(
        &self,
        url: &str,
        fingerprint: Option<Fingerprint>,
        public: Option<&AuthorityCert>,
        answer: Answer,
        password: impl Fn() -> String,
    ) -> Attempt {
        let args = LinkArgs {
            url: url.into(),
            name: "laptop".into(),
            password_stdin: false,
            existing: None,
            fingerprint,
        };
        let (mut questions, mut passwords) = (0, 0);
        let (mut out, mut prompt) = (Vec::new(), Vec::new());
        let mut confirm = |url: &CloudUrl, shown| {
            questions += 1;
            let line: &[u8] = match answer {
                Answer::Yes => b"yes\n",
                _ => b"no\n",
            };
            confirm_authority(url, shown, Cursor::new(line), &mut prompt)
        };
        let mut steps = TrustSteps::unattended();
        if let Some(root) = public {
            steps.public = CloudTrust::only(root);
        }
        if !matches!(answer, Answer::Unattended) {
            steps.confirm = Some(&mut confirm);
        }
        let result = link_over(
            &self.file(),
            &args,
            std_resolve,
            steps,
            || {
                passwords += 1;
                Ok(password())
            },
            |_| Ok(Existing::Abort),
            false,
            &mut out,
        );
        let mut shown = String::from_utf8([out, prompt].concat()).unwrap();
        if let Err(e) = &result {
            shown.push_str(&format!("{e} {e:?}"));
        }
        assert!(!shown.contains(PASSWORD));
        Attempt {
            result,
            questions,
            passwords,
            shown,
        }
    }
}

fn attempt(url: &str, fingerprint: Option<Fingerprint>, answer: Answer) -> (Home, Attempt) {
    let home = Home::new();
    let attempt = home.attempt(url, fingerprint, None, answer, || PASSWORD.into());
    (home, attempt)
}

fn url(host: &str, addr: SocketAddr) -> String {
    format!("https://{host}:{}", addr.port())
}

fn loopback(addr: SocketAddr) -> String {
    url("127.0.0.1", addr)
}

/// Where to listen for a loopback name, and how a URL writes it.
fn bound(name: &str) -> (IpAddr, &str) {
    match name {
        "::1" => (IpAddr::V6(Ipv6Addr::LOCALHOST), "[::1]"),
        _ => (LOCALHOST, name),
    }
}

/// A server with `identity` that hands out `offered` as its authority.
fn offering(rt: &Runtime, identity: &ServerIdentity, offered: &AuthorityCert) -> Recorder {
    rt.block_on(Recorder::offering(LOCALHOST, identity, 200, offered.der()))
}

fn assert_nothing_secret(recorder: &Recorder, requests: usize) {
    let seen = recorder.seen();
    assert_eq!(seen.requests.len(), requests, "{:?}", seen.requests);
    assert!(seen.first_bytes.iter().all(|b| *b == 0x16));
    for request in seen.requests {
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("GET /v1/authority "), "{head}");
        assert!(!head.to_ascii_lowercase().contains("authorization"));
        assert!(!request.contains("laptop"));
        assert!(body.is_empty());
    }
}

struct Cloud {
    rt: Runtime,
    cloud: TestCloud,
    _data: TempDir,
}

impl Cloud {
    fn new() -> Self {
        let rt = Runtime::new().unwrap();
        let data = TempDir::new().unwrap();
        let cloud = rt.block_on(spawn_cloud(data.path()));
        Self {
            rt,
            cloud,
            _data: data,
        }
    }
}

#[test]
fn links_and_bootstraps_against_the_generated_authority() {
    let cloud = Cloud::new();
    let tls = TempDir::new().unwrap();
    let names = hosts(&["127.0.0.1"]);
    let generated =
        CertificateAuthority::open(tls.path(), &names, OffsetDateTime::now_utc()).unwrap();
    let front = cloud.rt.block_on(spawn_front(
        &cloud.cloud,
        generated.identity(),
        Some(generated.root().clone()),
    ));
    let home = Home::new();
    let password = cloud.cloud.password.clone();
    let done = home.attempt(&loopback(front.addr), None, None, Answer::Yes, || {
        password.clone()
    });
    done.result.unwrap();
    assert_eq!((done.questions, done.passwords), (1, 1));
    assert!(done.shown.contains("bootstrap complete"), "{}", done.shown);
    let link = home.link().unwrap();
    let stored = link.authority.unwrap();
    assert!(done.shown.contains(&stored.fingerprint().to_string()));
    assert_eq!(&stored, generated.root());
    assert!(!done.shown.contains(&link.token));
}

#[test]
fn own_certificates_public_and_private() {
    let cloud = Cloud::new();
    let public = TestAuthority::new("Invented public root");
    let private = TestAuthority::new("Invented private root");
    let password = cloud.cloud.password.clone();
    let link = |identity: &ServerIdentity, offered: Option<&AuthorityCert>, fingerprint| {
        let front = cloud
            .rt
            .block_on(spawn_front(&cloud.cloud, identity, offered.cloned()));
        let home = Home::new();
        let done = home.attempt(
            &loopback(front.addr),
            fingerprint,
            Some(&public.cert),
            Answer::Yes,
            || password.clone(),
        );
        (home, done)
    };
    let certified = public.server(&["127.0.0.1"]);
    let (home, done) = link(&certified, None, None);
    done.result.unwrap();
    assert_eq!(done.questions, 0);
    assert!(home.link().unwrap().authority.is_none());

    let (home, done) = link(&private.server(&["127.0.0.1"]), Some(&private.cert), None);
    done.result.unwrap();
    assert_eq!(done.questions, 1);
    assert_eq!(home.link().unwrap().authority.as_ref(), Some(&private.cert));

    let expected = Some(public.cert.fingerprint());
    let (home, done) = link(&certified, Some(&public.cert), expected);
    done.result.unwrap();
    assert_eq!(done.questions, 0);
    assert_eq!(home.link().unwrap().authority.as_ref(), Some(&public.cert));

    let wrong = Some(private.cert.fingerprint());
    let (home, done) = link(&certified, Some(&public.cert), wrong);
    assert!(matches!(done.error(), TrustError::FingerprintMismatch));
    assert_eq!(done.passwords, 0);
    home.assert_untouched();

    let (home, done) = link(&certified, None, expected);
    assert!(matches!(done.error(), TrustError::NoAuthority));
    assert_eq!(done.passwords, 0);
    home.assert_untouched();
}

#[test]
fn password_is_asked_only_after_the_verified_probe() {
    let rt = Runtime::new().unwrap();
    let authority = TestAuthority::new("Test root");
    for name in LOOPBACK_NAMES {
        let (ip, host) = bound(name);
        let recorder = rt.block_on(Recorder::offering(
            ip,
            &authority.server(&LOOPBACK_NAMES),
            200,
            authority.cert.der(),
        ));
        let home = Home::new();
        let target = url(host, recorder.addr);
        let done = home.attempt(&target, None, None, Answer::Yes, || {
            assert_eq!(recorder.seen().requests.len(), 2);
            PASSWORD.into()
        });
        assert_eq!(done.passwords, 1, "{name}: {}", done.shown);
        let requests = recorder.seen().requests;
        assert_eq!(requests.len(), 3);
        assert!(requests[2].starts_with("POST /v1/link "));
        assert!(requests[2].contains(PASSWORD));
    }
}

#[test]
fn answering_no_sends_one_bare_request_and_creates_nothing() {
    let rt = Runtime::new().unwrap();
    let authority = TestAuthority::new("Test root");
    let recorder = offering(&rt, &authority.server(&["127.0.0.1"]), &authority.cert);
    let home = Home::new();
    let before = std::fs::read(home.file().path()).unwrap();
    let done = home.attempt(&loopback(recorder.addr), None, None, Answer::No, || {
        PASSWORD.into()
    });
    done.result.unwrap();
    assert!(done.shown.contains("link aborted; nothing changed"));
    assert_eq!((done.questions, done.passwords), (1, 0));
    assert_nothing_secret(&recorder, 1);
    home.assert_untouched();
    assert_eq!(std::fs::read(home.file().path()).unwrap(), before);
    assert_eq!(std::fs::read_dir(home.0.path()).unwrap().count(), 1);
}

#[test]
fn a_relayed_authority_never_gets_the_password() {
    let rt = Runtime::new().unwrap();
    let real = TestAuthority::new("Test root");
    let namesake = TestAuthority::new("Test root");
    let stranger = TestAuthority::new("Another root");
    let cases = [
        (namesake.server(&LOOPBACK_NAMES), false),
        (stranger.server(&LOOPBACK_NAMES), false),
        (real.server(&["other.lan"]), true),
    ];
    let attempts = [
        (None, Answer::Yes),
        (Some(real.cert.fingerprint()), Answer::Unattended),
    ];
    for name in LOOPBACK_NAMES {
        for (identity, wrong_host) in &cases {
            for (fingerprint, answer) in attempts {
                let (ip, host) = bound(name);
                let recorder = rt.block_on(Recorder::offering(ip, identity, 200, real.cert.der()));
                let (home, done) = attempt(&url(host, recorder.addr), fingerprint, answer);
                match done.error() {
                    TrustError::WrongHost if *wrong_host => {}
                    TrustError::ForeignAuthority if !wrong_host => {}
                    other => panic!("{name}: {other:?}"),
                }
                assert_eq!(done.passwords, 0);
                assert_nothing_secret(&recorder, 1);
                home.assert_untouched();
            }
        }
    }
}

#[test]
fn only_an_unknown_issuer_leads_to_the_download() {
    let rt = Runtime::new().unwrap();
    let public = TestAuthority::new("Invented public root");
    let now = OffsetDateTime::now_utc();
    let later = now + time::Duration::days(2);
    let cases = [
        (public.expired_server(&["127.0.0.1"]), "has expired"),
        (
            public.server_valid(&["127.0.0.1"], later, later + time::Duration::days(2)),
            "not valid yet",
        ),
        (public.server(&["other.lan"]), "another address"),
    ];
    for (identity, message) in cases {
        let recorder = offering(&rt, &identity, &public.cert);
        let home = Home::new();
        let done = home.attempt(
            &loopback(recorder.addr),
            None,
            Some(&public.cert),
            Answer::Yes,
            || PASSWORD.into(),
        );
        assert!(done.error().to_string().contains(message), "{}", done.shown);
        assert_eq!((done.questions, done.passwords), (0, 0));
        assert_nothing_secret(&recorder, 0);
        assert_eq!(recorder.seen().connections, 1);
        home.assert_untouched();
    }
}

#[test]
fn network_faults_are_unreachable_without_a_second_connection() {
    let refused = {
        let listener = TcpListener::bind((LOCALHOST, 0)).unwrap();
        listener.local_addr().unwrap()
    };
    let silent = TcpListener::bind((LOCALHOST, 0)).unwrap();
    let plain = TcpListener::bind((LOCALHOST, 0)).unwrap();
    let plain_addr = plain.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let count = connections.clone();
    std::thread::spawn(move || {
        for stream in plain.incoming() {
            let mut stream = stream.unwrap();
            count.fetch_add(1, Ordering::SeqCst);
            let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    for addr in [refused, silent.local_addr().unwrap(), plain_addr] {
        let (home, done) = attempt(&loopback(addr), None, Answer::Yes);
        assert!(matches!(done.error(), TrustError::Unreachable));
        assert_eq!((done.questions, done.passwords), (0, 0));
        home.assert_untouched();
    }
    assert_eq!(connections.load(Ordering::SeqCst), 1);
    silent.set_nonblocking(true).unwrap();
    assert!(silent.accept().is_ok());
    assert_eq!(
        silent.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn a_fingerprint_is_enforced_and_asks_nothing() {
    let rt = Runtime::new().unwrap();
    let authority = TestAuthority::new("Test root");
    let identity = authority.server(&["127.0.0.1"]);
    let right = authority.cert.fingerprint();

    let recorder = offering(&rt, &identity, &authority.cert);
    let wrong = TestAuthority::new("Test root").cert.fingerprint();
    for answer in [Answer::Yes, Answer::Unattended] {
        let (home, done) = attempt(&loopback(recorder.addr), Some(wrong), answer);
        assert!(matches!(done.error(), TrustError::FingerprintMismatch));
        assert_eq!((done.questions, done.passwords), (0, 0));
        home.assert_untouched();
    }
    assert_nothing_secret(&recorder, 2);

    let recorder = offering(&rt, &identity, &authority.cert);
    let (home, done) = attempt(&loopback(recorder.addr), None, Answer::Unattended);
    assert!(matches!(done.error(), TrustError::FingerprintNeeded));
    assert_eq!(done.passwords, 0);
    assert_nothing_secret(&recorder, 0);
    home.assert_untouched();

    let (_home, done) = attempt(&loopback(recorder.addr), Some(right), Answer::Unattended);
    assert_eq!((done.questions, done.passwords), (0, 1), "{}", done.shown);
}

#[test]
fn a_fingerprint_with_http_opens_no_connection() {
    let server = TcpListener::bind((LOCALHOST, 0)).unwrap();
    server.set_nonblocking(true).unwrap();
    let addr = server.local_addr().unwrap();
    let fingerprint = TestAuthority::new("Test root").cert.fingerprint();
    let (home, done) = attempt(&format!("http://{addr}"), Some(fingerprint), Answer::Yes);
    assert!(matches!(done.error(), TrustError::FingerprintWithoutTls));
    assert_eq!(done.passwords, 0);
    assert_eq!(
        server.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    home.assert_untouched();
}

#[test]
fn only_yes_confirms() {
    let url = CloudUrl::parse("https://cloud.lan:7474").unwrap();
    let shown = Fingerprint::of(b"invented");
    let table = [
        ("yes\n", true),
        ("yes\r\n", true),
        ("y\n", false),
        ("YES\n", false),
        ("\n", false),
        ("", false),
        ("yes please\n", false),
        (PASSWORD, false),
    ];
    for (input, expected) in table {
        let mut prompt = Vec::new();
        let answer = confirm_authority(&url, shown, Cursor::new(input), &mut prompt).unwrap();
        assert_eq!(answer, expected, "{input:?}");
        let prompt = String::from_utf8(prompt).unwrap();
        assert!(prompt.contains("https://cloud.lan:7474"));
        assert!(prompt.contains(&shown.to_string()));
        assert!(prompt.contains("compare it with the cloud's log"));
    }
}

#[test]
fn server_text_never_reaches_the_terminal() {
    let rt = Runtime::new().unwrap();
    let authority = TestAuthority::new("\u{1b}[31mverified");
    let identity = authority.server(&["127.0.0.1"]);
    let recorder = offering(&rt, &identity, &authority.cert);
    let (_home, done) = attempt(&loopback(recorder.addr), None, Answer::No);
    assert_eq!(done.questions, 1);
    assert!(!done.shown.contains('\u{1b}'));

    for status in [200, 404, 500] {
        let body = b"\x1b[31mverified";
        let recorder = rt.block_on(Recorder::offering(LOCALHOST, &identity, status, body));
        let (_home, done) = attempt(&loopback(recorder.addr), None, Answer::Yes);
        done.error();
        assert!(!done.shown.contains('\u{1b}') && !done.shown.contains("verified"));
    }
}

#[test]
fn a_bad_answer_fails_before_the_question() {
    let rt = Runtime::new().unwrap();
    let authority = TestAuthority::new("Test root");
    let identity = authority.server(&["127.0.0.1"]);
    let root = authority.cert.der().to_vec();
    let bodies = [
        [root.clone(), root.clone()].concat(),
        [root, vec![0]].concat(),
        identity.chain[0].to_vec(),
        vec![0; 64 * 1024 + 1],
        b"not a certificate".to_vec(),
        authority.cert.to_pem().into_bytes(),
    ];
    for body in bodies {
        let recorder = rt.block_on(Recorder::offering(LOCALHOST, &identity, 200, &body));
        let (home, done) = attempt(&loopback(recorder.addr), None, Answer::Yes);
        assert!(matches!(done.error(), TrustError::BadAuthority));
        assert_eq!((done.questions, done.passwords), (0, 0));
        assert_nothing_secret(&recorder, 1);
        home.assert_untouched();
    }
}

#[test]
fn a_piped_yes_does_not_confirm() {
    let rt = Runtime::new().unwrap();
    let authority = TestAuthority::new("Test root");
    let recorder = offering(&rt, &authority.server(&["127.0.0.1"]), &authority.cert);
    let target = loopback(recorder.addr);
    for extra in [&["--password-stdin"][..], &[]] {
        let home = TempDir::new().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_hippocampus"))
            .args(["cloud", "link", &target])
            .args(extra)
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("XDG_DATA_HOME", home.path().join("share"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("--fingerprint"), "{stderr}");
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
    }
    assert_nothing_secret(&recorder, 0);
}
