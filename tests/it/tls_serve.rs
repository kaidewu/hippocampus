//! The real binary: which settings serve HTTPS, plain HTTP, or nothing.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hippocampus::domain::Fingerprint;
use hippocampus::schemas::config::Config;
use hippocampus::services::CertificateAuthority;
use tempfile::TempDir;
use time::OffsetDateTime;

use crate::common::tls::{agent, certificate, hosts, snapshot};

const LIMIT: Duration = Duration::from_secs(30);
const BANNER: &str = "admin password (shown once)";

/// `serve` with nothing of the developer's environment or home directory.
pub(crate) fn serve(home: &Path, args: &[&str], env: &[(&str, &str)]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hippocampus"));
    command
        .arg("serve")
        .args(args)
        .env_remove("HIPPOCAMPUS_TLS")
        .env_remove("HIPPOCAMPUS_TLS_HOSTS")
        .env_remove("HIPPOCAMPUS_TLS_CERT")
        .env_remove("HIPPOCAMPUS_TLS_KEY")
        .env_remove("HIPPOCAMPUS_TLS_AUTHORITY")
        .env_remove("HIPPOCAMPUS_DATABASE_URL")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("share"))
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    command
}

pub(crate) fn cloud(dir: &Path, addr: &str, extra: &[&str], env: &[(&str, &str)]) -> Command {
    let data = dir.join("data");
    let mut args = vec!["--cloud", "--addr", addr, "--data-dir"];
    args.push(data.to_str().unwrap());
    args.extend(extra);
    serve(dir, &args, env)
}

pub(crate) struct Running {
    child: Child,
    pub(crate) addr: SocketAddr,
    log: Arc<Mutex<String>>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Running {
    pub(crate) fn start(mut command: Command) -> Self {
        let mut child = command.spawn().unwrap();
        let stderr = BufReader::new(child.stderr.take().unwrap());
        let log = Arc::new(Mutex::new(String::new()));
        let (port_out, port_in) = mpsc::channel();
        let lines = log.clone();
        std::thread::spawn(move || {
            for line in stderr.lines().map_while(Result::ok) {
                let mut log = lines.lock().unwrap();
                log.push_str(&line);
                log.push('\n');
                if line.contains("serving") {
                    let _ = port_out.send(value(&line, "port=").parse::<u16>().unwrap());
                }
            }
        });
        let mut running = Self {
            child,
            addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            log,
        };
        let port = port_in.recv_timeout(LIMIT);
        running
            .addr
            .set_port(port.unwrap_or_else(|_| panic!("not serving:\n{}", running.log())));
        running
    }

    pub(crate) fn log(&self) -> String {
        self.log.lock().unwrap().clone()
    }

    pub(crate) fn stop(mut self) {
        let pid = self.child.id().to_string();
        assert!(Command::new("kill").arg(pid).status().unwrap().success());
        assert!(wait(&mut self.child).success(), "{}", self.log());
    }
}

fn wait(child: &mut Child) -> ExitStatus {
    let deadline = Instant::now() + LIMIT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the service did not exit");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn value<'a>(line: &'a str, key: &str) -> &'a str {
    let rest = line.split_once(key).unwrap().1;
    rest.split_whitespace().next().unwrap()
}

/// What the port answers to a request sent in clear.
pub(crate) fn plain(addr: SocketAddr) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(LIMIT)).unwrap();
    let request = format!("GET /api/session HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    String::from_utf8_lossy(&answer).into_owned()
}

fn assert_https(dir: &Path, service: &Running) {
    let root = certificate(&dir.join("data/tls/root.crt"));
    agent(&root, service.addr)
        .get("https://cloud.lan/api/session")
        .call()
        .unwrap();
    assert!(!plain(service.addr).contains("HTTP/"));
}

pub(crate) fn fails(mut command: Command, addr: SocketAddr, named: &str) {
    let mut child = command.spawn().unwrap();
    let status = wait(&mut child);
    let mut log = String::new();
    child.stderr.unwrap().read_to_string(&mut log).unwrap();
    assert!(!status.success(), "{log}");
    assert!(log.contains(named), "{named} not in: {log}");
    assert!(!log.contains(BANNER), "{log}");
    assert!(TcpStream::connect(addr).is_err(), "{log}");
}

pub(crate) fn free_addr() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap()
}

#[test]
fn wrong_settings_stop_the_start_and_leave_the_port_closed() {
    type Case<'a> = (&'a [&'a str], &'a [(&'a str, &'a str)], &'a str);
    const ON: (&str, &str) = ("HIPPOCAMPUS_TLS", "true");
    let cases: &[Case] = &[
        (&["--tls"], &[], "--tls-host"),
        (&["--tls-host", "cloud.lan"], &[], "HIPPOCAMPUS_TLS;"),
        (
            &["--tls=yes", "--tls-host", "cloud.lan"],
            &[],
            "HIPPOCAMPUS_TLS ",
        ),
        (
            &[],
            &[
                ("HIPPOCAMPUS_TLS", "on"),
                ("HIPPOCAMPUS_TLS_HOSTS", "a.lan"),
            ],
            "HIPPOCAMPUS_TLS ",
        ),
        (
            &["--tls", "--tls-host", "8.8.8.8"],
            &[],
            "HIPPOCAMPUS_TLS_HOSTS",
        ),
        (
            &[],
            &[ON, ("HIPPOCAMPUS_TLS_HOSTS", "cloud.lan,*.lan")],
            "HIPPOCAMPUS_TLS_HOSTS",
        ),
        (
            &[],
            &[ON, ("HIPPOCAMPUS_TLS_HOSTS", "cloud.lan,")],
            "HIPPOCAMPUS_TLS_HOSTS",
        ),
    ];
    for (args, env, named) in cases {
        let dir = TempDir::new().unwrap();
        let addr = free_addr();
        fails(cloud(dir.path(), &addr.to_string(), args, env), addr, named);
        assert!(!dir.path().join("data/tls").exists(), "{args:?} {env:?}");
    }
}

#[test]
fn a_damaged_chain_stops_the_start() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    fs::create_dir(&data).unwrap();
    CertificateAuthority::open(&data, &hosts(&["cloud.lan"]), OffsetDateTime::now_utc()).unwrap();
    fs::write(data.join("tls/server.pem"), "").unwrap();
    let addr = free_addr();
    let flags = ["--tls", "--tls-host", "cloud.lan"];
    fails(
        cloud(dir.path(), &addr.to_string(), &flags, &[]),
        addr,
        "server.pem",
    );
}

#[test]
fn tls_without_the_cloud_is_refused() {
    let dir = TempDir::new().unwrap();
    let addr = free_addr().to_string();
    for (args, env) in [
        (&["--tls"][..], &[][..]),
        (&["--tls-host", "cloud.lan"], &[]),
        (&[], &[("HIPPOCAMPUS_TLS", "1")]),
    ] {
        let mut all = vec!["--addr", &addr];
        all.extend(args);
        fails(
            serve(dir.path(), &all, env),
            addr.parse().unwrap(),
            "--cloud",
        );
    }
}

#[test]
fn an_unset_or_false_switch_serves_plain_http() {
    let hosts = ("HIPPOCAMPUS_TLS_HOSTS", "cloud.lan");
    for env in [
        &[][..],
        &[("HIPPOCAMPUS_TLS", ""), ("HIPPOCAMPUS_TLS_HOSTS", "")],
        &[("HIPPOCAMPUS_TLS", "false"), hosts],
        &[("HIPPOCAMPUS_TLS", "0"), hosts],
    ] {
        let dir = TempDir::new().unwrap();
        let service = Running::start(cloud(dir.path(), "127.0.0.1:0", &[], env));
        assert!(plain(service.addr).starts_with("HTTP/1.1"), "{env:?}");
        assert!(!service.log().contains("tls on"), "{env:?}");
        assert!(!dir.path().join("data/tls").exists(), "{env:?}");
        service.stop();
    }
}

#[test]
fn the_logged_fingerprint_is_the_root_on_every_tls_start() {
    let dir = TempDir::new().unwrap();
    let on = || {
        let env = [
            ("HIPPOCAMPUS_TLS", "1"),
            ("HIPPOCAMPUS_TLS_HOSTS", "cloud.lan,127.0.0.1"),
        ];
        Running::start(cloud(dir.path(), "127.0.0.1:0", &[], &env))
    };
    let tls = dir.path().join("data/tls");
    let mut logs = String::new();
    let mut fingerprints = Vec::new();
    for (start, authority) in ["created", "loaded", "loaded"].into_iter().enumerate() {
        if start == 2 {
            let off = Running::start(cloud(dir.path(), "127.0.0.1:0", &["--tls=false"], &[]));
            assert!(plain(off.addr).starts_with("HTTP/1.1"));
            off.stop();
        }
        let service = on();
        assert_https(dir.path(), &service);
        let log = service.log();
        let line = log.lines().find(|l| l.contains("tls on")).unwrap();
        assert!(
            line.contains(&format!("authority=\"{authority}\"")),
            "{line}"
        );
        fingerprints.push(value(line, "fingerprint=").to_owned());
        service.stop();
        logs.push_str(&log);
    }
    let root = Fingerprint::of(&certificate(&tls.join("root.crt"))).to_string();
    assert_eq!(fingerprints, vec![root; 3]);

    assert_no_key(&tls, &logs);
}

fn assert_no_key(tls: &Path, text: &str) {
    assert!(!text.contains("PRIVATE KEY"));
    for file in ["intermediate.pem", "server.pem"] {
        let pem = fs::read_to_string(tls.join(file)).unwrap();
        let key = pem.split_once("PRIVATE KEY-----").unwrap().1;
        for line in key.lines().filter(|l| !l.is_empty() && !l.starts_with('-')) {
            assert!(!text.contains(line), "{file}");
        }
    }
}

/// A device command in `home`, fed `input`.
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
    // A command that reads nothing may already have exited.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().unwrap();
    let shown = [output.stdout, output.stderr].concat();
    (
        output.status.success(),
        String::from_utf8_lossy(&shown).into_owned(),
    )
}

#[test]
fn link_over_https_and_export_the_authority_with_the_real_binaries() {
    const PASSWORD: &str = "INVENTEDPASSWORD0123456789";
    let dir = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let password_file = dir.path().join("admin-password");
    fs::write(&password_file, PASSWORD).unwrap();
    let flags = [
        "--tls",
        "--tls-host",
        "127.0.0.1",
        "--admin-password-file",
        password_file.to_str().unwrap(),
    ];
    let mut command = cloud(dir.path(), "127.0.0.1:0", &flags, &[]);
    let stdout = dir.path().join("stdout");
    command.stdout(fs::File::create(&stdout).unwrap());
    let service = Running::start(command);
    let log = service.log();
    let line = log.lines().find(|l| l.contains("tls on")).unwrap();
    let fingerprint = value(line, "fingerprint=");
    let url = format!("https://{}", service.addr);

    let link = [
        "cloud",
        "link",
        &url,
        "--password-stdin",
        "--fingerprint",
        fingerprint,
    ];
    let (linked, link_shown) = device(home.path(), &link, &format!("{PASSWORD}\n"));
    assert!(linked, "{link_shown}");
    let exported = home.path().join("authority.crt");
    let ca = ["cloud", "ca", exported.to_str().unwrap()];
    let (done, ca_shown) = device(home.path(), &ca, "");
    assert!(done, "{ca_shown}");
    assert!(ca_shown.contains(fingerprint), "{ca_shown}");
    let tls = dir.path().join("data/tls");
    assert_eq!(certificate(&exported), certificate(&tls.join("root.crt")));

    let written = fs::read_to_string(&exported).unwrap();
    let (done, again) = device(home.path(), &ca, "");
    assert!(!done && again.contains("already exists"), "{again}");
    assert_eq!(fs::read_to_string(&exported).unwrap(), written);

    let (_, config) = snapshot(home.path())
        .into_iter()
        .find(|(name, _)| name.ends_with("config.json"))
        .unwrap();
    let config: Config = serde_json::from_slice(&config).unwrap();
    let token = config.cloud.unwrap().token;
    let log = service.log();
    service.stop();
    let all = [
        log,
        fs::read_to_string(stdout).unwrap(),
        link_shown,
        ca_shown,
        again,
        written,
    ]
    .concat();
    assert!(!all.contains(PASSWORD));
    assert!(!all.contains(&token));
    assert_no_key(&tls, &all);
}

#[test]
fn the_local_service_stays_on_http() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("h.db");
    let model = dir.path().join("model");
    let args = [
        "--addr",
        "127.0.0.1:0",
        "--db",
        db.to_str().unwrap(),
        "--model-dir",
        model.to_str().unwrap(),
    ];
    let service = Running::start(serve(dir.path(), &args, &[]));
    assert!(plain(service.addr).starts_with("HTTP/1.1"));
    service.stop();
}
