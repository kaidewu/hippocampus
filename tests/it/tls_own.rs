//! The owner's certificate and the route that publishes the authority.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::fs;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hippocampus::cli::own_cert::{
    OwnCertError, OwnCertFiles, OwnCertProblem, OwnCertificate, OwnSetting,
};
use hippocampus::domain::Fingerprint;
use hippocampus::services::CertificateAuthority;
use tempfile::TempDir;
use time::OffsetDateTime;

use crate::common::certs::{TestAuthority, expired_authority_pem, identity_pem, self_signed_pem};
use crate::common::tls::{agent, certificate, hosts, snapshot};
use crate::tls_serve::{Running, cloud, fails, free_addr, plain, serve};

const NAMES: [&str; 1] = ["cloud.lan"];
const URL: &str = "https://cloud.lan/v1/authority";

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, text).unwrap();
    path
}

fn files(dir: &Path, chain: &str, key: &str, authority: Option<&str>) -> OwnCertFiles {
    OwnCertFiles {
        certificate: write(dir, "own.crt", chain),
        key: write(dir, "own.key", key),
        authority: authority.map(|text| write(dir, "own-ca.pem", text)),
    }
}

fn refused(files: &OwnCertFiles) -> (OwnSetting, OwnCertProblem, String) {
    let error = OwnCertificate::open(files, OffsetDateTime::now_utc())
        .err()
        .unwrap();
    let text = format!("{error} {error:?}");
    match error {
        OwnCertError::Invalid {
            setting, problem, ..
        } => (setting, problem, text),
        OwnCertError::Read { .. } => panic!("{text}"),
    }
}

/// No line of any key appears in `text`.
fn assert_no_key(text: &str, keys: &[&str]) {
    assert!(!text.contains("PRIVATE KEY"), "{text}");
    for key in keys {
        for line in key.lines().filter(|l| !l.is_empty() && !l.starts_with('-')) {
            assert!(!text.contains(line), "{text}");
        }
    }
}

#[test]
fn files_that_do_not_belong_together_name_their_setting() {
    use OwnCertProblem as P;
    use OwnSetting::{Authority, Certificate, Key};
    let root = TestAuthority::new("root");
    let intermediate = root.intermediate("intermediate");
    let other = TestAuthority::new("other");
    let (leaf, key) = identity_pem(&root.server(&NAMES));
    let (_, foreign_key) = identity_pem(&other.server(&NAMES));
    let (expired, expired_key) = identity_pem(&root.expired_server(&NAMES));
    let (nameless, nameless_key) = identity_pem(&root.server(&[]));
    let (ca, ca_key) = self_signed_pem(&NAMES, true);
    let (below, below_key) = identity_pem(&intermediate.server(&NAMES));
    let root_pem = root.cert.to_pem();
    let two = format!("{root_pem}{}", other.cert.to_pem());
    let foreign = other.cert.to_pem();
    let old_root = expired_authority_pem();
    let encrypted =
        "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----\n";
    let legacy = "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\n\nAAAA\n-----END RSA PRIVATE KEY-----\n";

    type Case<'a> = (
        &'a str,
        &'a str,
        Option<&'a str>,
        OwnSetting,
        OwnCertProblem,
    );
    let cases: &[Case] = &[
        ("", &key, None, Certificate, P::NoCertificate),
        (&leaf, &foreign_key, None, Key, P::KeyMismatch),
        (&leaf, encrypted, None, Key, P::NoKey),
        (&leaf, legacy, None, Key, P::NoKey),
        (&leaf, "", None, Key, P::NoKey),
        (&expired, &expired_key, None, Certificate, P::Expired),
        (&nameless, &nameless_key, None, Certificate, P::NoName),
        (&ca, &ca_key, Some(&ca), Certificate, P::LeafIsAuthority),
        (&leaf, &key, Some(&foreign), Authority, P::Unverified),
        (
            &below,
            &below_key,
            Some(&root_pem),
            Authority,
            P::Unverified,
        ),
        (&leaf, &key, Some(&two), Authority, P::NotOneAuthority),
        (&leaf, &key, Some(&leaf), Authority, P::NotOneAuthority),
        (&leaf, &key, Some(&old_root), Authority, P::Expired),
    ];
    for (chain, key_pem, authority, setting, problem) in cases {
        let dir = TempDir::new().unwrap();
        let (got_setting, got_problem, text) =
            refused(&files(dir.path(), chain, key_pem, *authority));
        assert_eq!((got_setting, got_problem), (*setting, *problem), "{text}");
        assert!(text.contains(&setting.to_string()), "{text}");
        assert_no_key(&text, &[&key, &foreign_key, &expired_key]);
    }
}

#[test]
fn an_unreadable_file_names_its_setting() {
    let root = TestAuthority::new("root");
    let (leaf, key) = identity_pem(&root.server(&NAMES));
    for broken in [
        OwnSetting::Certificate,
        OwnSetting::Key,
        OwnSetting::Authority,
    ] {
        let dir = TempDir::new().unwrap();
        let mut files = files(dir.path(), &leaf, &key, Some(&root.cert.to_pem()));
        let missing = dir.path().join("missing");
        match broken {
            OwnSetting::Certificate => files.certificate = missing,
            OwnSetting::Key => files.key = missing,
            OwnSetting::Authority => files.authority = Some(missing),
        }
        let error = OwnCertificate::open(&files, OffsetDateTime::now_utc())
            .err()
            .unwrap();
        assert!(matches!(&error, OwnCertError::Read { setting, .. } if *setting == broken));
        assert!(error.to_string().contains(&broken.to_string()), "{error}");
    }
}

fn own_cloud(dir: &Path, files: &OwnCertFiles) -> std::process::Command {
    let mut args = vec![
        "--tls",
        "--tls-cert",
        files.certificate.to_str().unwrap(),
        "--tls-key",
        files.key.to_str().unwrap(),
    ];
    if let Some(authority) = &files.authority {
        args.extend(["--tls-authority", authority.to_str().unwrap()]);
    }
    cloud(dir, "127.0.0.1:0", &args, &[])
}

/// Status and body of a request for the authority over TLS.
fn fetch(
    root: &TestAuthority,
    addr: SocketAddr,
    method: &str,
    origin: Option<&str>,
) -> (u16, Vec<u8>) {
    let mut request = ureq::http::Request::builder().method(method).uri(URL);
    if let Some(origin) = origin {
        request = request.header("Origin", origin);
    }
    let mut response = agent(root.cert.der(), addr)
        .run(request.body(Vec::new()).unwrap())
        .unwrap();
    let status = response.status().as_u16();
    (status, response.body_mut().read_to_vec().unwrap())
}

#[test]
fn a_private_chain_is_served_with_only_its_root() {
    let root = TestAuthority::new("root");
    let intermediate = root.intermediate("intermediate");
    let (leaf, key) = identity_pem(&intermediate.server(&NAMES));
    let chain = format!("{leaf}{}", intermediate.cert.to_pem());
    let dir = TempDir::new().unwrap();
    let with_key = format!("{}{}", root.key_pem, root.cert.to_pem());
    let files = files(dir.path(), &chain, &key, Some(&with_key));

    let service = Running::start(own_cloud(dir.path(), &files));
    let (status, body) = fetch(&root, service.addr, "GET", None);
    assert_eq!((status, body.as_slice()), (200, root.cert.der().as_ref()));
    assert_eq!(fetch(&root, service.addr, "POST", None).0, 405);
    let browser = fetch(&root, service.addr, "GET", Some("https://cloud.lan"));
    assert_eq!(browser.0, 403);
    assert!(!plain(service.addr).contains("HTTP/"));

    let log = service.log();
    let logged = format!("fingerprint={}", Fingerprint::of(root.cert.der()));
    assert!(log.contains(&logged), "{log}");
    assert_no_key(&log, &[&key, &root.key_pem]);
    service.stop();
    assert!(!dir.path().join("data/tls").exists());
}

#[test]
fn without_an_authority_file_nothing_is_published() {
    let root = TestAuthority::new("root");
    let (leaf, key) = identity_pem(&root.server(&NAMES));
    let dir = TempDir::new().unwrap();
    // The root in the chain file is not an authority the cloud offers.
    let chain = format!("{leaf}{}", root.cert.to_pem());
    let files = files(dir.path(), &chain, &key, None);

    let service = Running::start(own_cloud(dir.path(), &files));
    assert_eq!(fetch(&root, service.addr, "GET", None).0, 404);
    let log = service.log();
    assert!(log.contains("public authority"), "{log}");
    assert_no_key(&log, &[&key]);
    service.stop();
}

#[test]
fn the_generated_root_is_published_and_plain_http_has_none() {
    let dir = TempDir::new().unwrap();
    let on = ["--tls", "--tls-host", "cloud.lan"];
    let service = Running::start(cloud(dir.path(), "127.0.0.1:0", &on, &[]));
    let root = certificate(&dir.path().join("data/tls/root.crt"));
    let mut response = agent(&root, service.addr).get(URL).call().unwrap();
    assert_eq!(response.headers()["content-type"], "application/pkix-cert");
    assert_eq!(response.body_mut().read_to_vec().unwrap(), root.as_ref());
    service.stop();

    // An explicit `false` is off, whatever else is set.
    let env = [
        ("HIPPOCAMPUS_TLS", "false"),
        ("HIPPOCAMPUS_TLS_CERT", "/nowhere"),
    ];
    let service = Running::start(cloud(dir.path(), "127.0.0.1:0", &[], &env));
    let url = format!("http://{}/v1/authority", service.addr);
    let error = ureq::get(url).call().err().unwrap();
    assert!(matches!(error, ureq::Error::StatusCode(404)), "{error}");
    service.stop();
}

#[test]
fn wrong_own_settings_stop_the_start_and_leave_the_port_closed() {
    let root = TestAuthority::new("root");
    let (leaf, key) = identity_pem(&root.server(&NAMES));
    let (_, other_key) = identity_pem(&root.server(&NAMES));
    let sources = TempDir::new().unwrap();
    let cert = write(sources.path(), "own.crt", &leaf);
    let good = write(sources.path(), "own.key", &key);
    let bad = write(sources.path(), "other.key", &other_key);
    let (cert, good, bad) = (
        cert.to_str().unwrap(),
        good.to_str().unwrap(),
        bad.to_str().unwrap(),
    );
    let pair = ["--tls", "--tls-cert", cert, "--tls-key", good];

    type Case<'a> = (Vec<&'a str>, Vec<(&'a str, &'a str)>, &'a str);
    let cases: Vec<Case> = vec![
        (
            vec!["--tls", "--tls-cert", cert],
            vec![],
            "without --tls-key",
        ),
        (
            vec!["--tls", "--tls-key", good],
            vec![],
            "without --tls-cert",
        ),
        (
            vec!["--tls", "--tls-authority", cert],
            vec![],
            "--tls-authority / HIPPOCAMPUS_TLS_AUTHORITY is set without --tls-cert",
        ),
        (
            vec!["--tls"],
            vec![("HIPPOCAMPUS_TLS_CERT", cert), ("HIPPOCAMPUS_TLS_KEY", "")],
            "without --tls-key",
        ),
        (
            vec!["--tls"],
            vec![("HIPPOCAMPUS_TLS_CERT", "")],
            "--tls-cert",
        ),
        (
            vec!["--tls-cert", cert, "--tls-key", good],
            vec![],
            "--tls-cert / HIPPOCAMPUS_TLS_CERT is set without --tls ",
        ),
        (
            [&pair[..], &["--tls-host", "cloud.lan"]].concat(),
            vec![],
            "cannot be used with --tls-host",
        ),
        (
            vec!["--tls", "--tls-cert", cert, "--tls-key", bad],
            vec![],
            "--tls-key / HIPPOCAMPUS_TLS_KEY",
        ),
        (
            vec!["--tls", "--tls-cert", cert],
            vec![("HIPPOCAMPUS_TLS_KEY", &key)],
            "HIPPOCAMPUS_TLS_KEY must be the path",
        ),
    ];
    for (args, env, named) in cases {
        let dir = TempDir::new().unwrap();
        let addr = free_addr();
        let command = cloud(dir.path(), &addr.to_string(), &args, &env);
        fails(command, addr, named);
        assert!(!dir.path().join("data/tls").exists(), "{args:?}");
    }

    let dir = TempDir::new().unwrap();
    let addr = free_addr();
    let mut command = cloud(
        dir.path(),
        &addr.to_string(),
        &["--tls"],
        &[("HIPPOCAMPUS_TLS_KEY", &key)],
    );
    let output = command.output().unwrap();
    assert_no_key(&String::from_utf8_lossy(&output.stderr), &[&key]);

    let local = serve(
        dir.path(),
        &["--addr", "127.0.0.1:0"],
        &[("HIPPOCAMPUS_TLS_CERT", cert)],
    );
    fails(local, free_addr(), "--cloud");
}

/// Names, modes and bytes of everything under `dir`, directories included.
fn state(dir: &Path) -> (Vec<u32>, BTreeMap<String, Vec<u8>>) {
    let mut modes = Vec::new();
    for sub in ["tls", "tls.tmp"] {
        let sub = dir.join(sub);
        let mut paths: Vec<PathBuf> = fs::read_dir(&sub)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        paths.sort();
        paths.push(sub);
        for path in paths {
            modes.push(fs::metadata(path).unwrap().permissions().mode());
        }
    }
    let mut files = snapshot(&dir.join("tls"));
    for (name, bytes) in snapshot(&dir.join("tls.tmp")) {
        files.insert(format!("tmp/{name}"), bytes);
    }
    (modes, files)
}

#[test]
fn the_own_mode_leaves_a_generated_chain_alone() {
    let dir = TempDir::new().unwrap();
    let data = dir.path().join("data");
    fs::create_dir(&data).unwrap();
    CertificateAuthority::open(&data, &hosts(&NAMES), OffsetDateTime::now_utc()).unwrap();
    fs::set_permissions(
        data.join("tls/server.pem"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    fs::create_dir(data.join("tls.tmp")).unwrap();
    write(&data.join("tls.tmp"), "server.pem", "stale");
    let before = state(&data);

    let root = TestAuthority::new("root");
    let (leaf, key) = identity_pem(&root.server(&NAMES));
    let files = files(dir.path(), &leaf, &key, Some(&root.cert.to_pem()));
    let service = Running::start(own_cloud(dir.path(), &files));
    assert_eq!(fetch(&root, service.addr, "GET", None).0, 200);
    service.stop();

    assert_eq!(state(&data), before);
}
