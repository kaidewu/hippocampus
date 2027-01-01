#![cfg(unix)]

use std::fs;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use axum::Router;
use axum::routing::get;
use hippocampus::api::tls::{TlsLimits, TlsListener, serve_tls, server_config};

use hippocampus::domain::Fingerprint;
use hippocampus::services::{AuthorityError, CertificateAuthority, ServerIdentity};
use rcgen::{
    BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    PublicKeyData,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use time::OffsetDateTime;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use x509_parser::certificate::X509Certificate;

use crate::common::tls::{agent, certificate, day, hosts, snapshot};

const FILES: [&str; 3] = ["tls/root.crt", "tls/intermediate.pem", "tls/server.pem"];

fn open(dir: &Path, names: &[&str], days: i64) -> Result<CertificateAuthority, AuthorityError> {
    CertificateAuthority::open(dir, &hosts(names), day(days))
}

fn new_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    open(dir.path(), &["cloud.lan", "192.168.1.2"], 0).unwrap();
    dir
}

fn failure(dir: &Path, days: i64) -> AuthorityError {
    open(dir, &["cloud.lan", "192.168.1.2"], days)
        .err()
        .expect("open must fail")
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn with_cert<T>(path: &Path, read: impl FnOnce(&X509Certificate<'_>) -> T) -> T {
    let der = certificate(path);
    let (_, cert) = x509_parser::parse_x509_certificate(&der).unwrap();
    read(&cert)
}

/// The base64 key blocks of a PEM text.
fn keys(text: &str) -> Vec<String> {
    text.split("-----BEGIN PRIVATE KEY-----")
        .skip(1)
        .map(|rest| rest.split("-----END").next().unwrap().trim().to_string())
        .collect()
}

#[test]
fn first_start_writes_a_private_chain_without_the_root_key() {
    let dir = tempfile::tempdir().unwrap();
    let authority = open(dir.path(), &["cloud.lan", "192.168.1.2"], 0).unwrap();
    assert!(authority.created());
    let root = dir.path().join("tls/root.crt");
    assert_eq!(
        authority.fingerprint(),
        Fingerprint::of(&certificate(&root))
    );
    assert_eq!(mode(&dir.path().join("tls")), 0o700);
    let files = snapshot(dir.path());
    assert_eq!(files.len(), 3);
    for name in FILES {
        assert_eq!(mode(&dir.path().join(name)), 0o600, "{name}");
    }

    let root_public = with_cert(&root, |c| c.public_key().raw.to_vec());
    let found: Vec<KeyPair> = files
        .values()
        .flat_map(|bytes| keys(&String::from_utf8_lossy(bytes)))
        .map(|body| {
            let pem = format!("-----BEGIN PRIVATE KEY-----\n{body}\n-----END PRIVATE KEY-----\n");
            KeyPair::from_pem(&pem).unwrap()
        })
        .collect();
    assert_eq!(found.len(), 2);
    assert!(
        found
            .iter()
            .all(|k| k.subject_public_key_info() != root_public)
    );
    assert_eq!(authority.identity().chain.len(), 2);
}

#[test]
fn certificates_carry_the_limits_and_start_a_day_early() {
    let dir = new_dir();
    let path = |name: &str| dir.path().join(name);
    for name in FILES {
        with_cert(&path(name), |c| {
            assert_eq!(c.validity().not_before.to_datetime(), day(-1), "{name}");
            // OID of prime256v1.
            let curve = c.public_key().algorithm.parameters.as_ref().unwrap();
            assert_eq!(
                curve.as_oid().unwrap().to_id_string(),
                "1.2.840.10045.3.1.7"
            );
        });
    }
    with_cert(&path("tls/root.crt"), |c| {
        let basic = c.basic_constraints().unwrap().unwrap().value;
        assert_eq!((basic.ca, basic.path_len_constraint), (true, Some(1)));
        assert_eq!(c.validity().not_after.to_datetime(), day(3649));
    });
    with_cert(&path("tls/intermediate.pem"), |c| {
        let basic = c.basic_constraints().unwrap().unwrap().value;
        assert_eq!((basic.ca, basic.path_len_constraint), (true, Some(0)));
        let names = c.name_constraints().unwrap().unwrap();
        assert!(names.critical);
        assert_eq!(names.value.permitted_subtrees.as_ref().unwrap().len(), 10);
        assert!(c.extended_key_usage().unwrap().unwrap().value.server_auth);
    });
    with_cert(&path("tls/server.pem"), |c| {
        assert!(c.extended_key_usage().unwrap().unwrap().value.server_auth);
        assert_eq!(c.validity().not_after.to_datetime(), day(396));
    });
}

#[test]
fn restart_keeps_the_chain_and_a_host_change_keeps_the_root() {
    let dir = new_dir();
    let before = snapshot(dir.path());
    let first = open(dir.path(), &["192.168.1.2", "CLOUD.lan", "cloud.lan"], 1).unwrap();
    assert!(!first.created());
    assert_eq!(snapshot(dir.path()), before);

    for names in [&["cloud.lan", "192.168.1.2", "::1"][..], &["cloud.lan"]] {
        let old = snapshot(dir.path());
        let next = open(dir.path(), names, 1).unwrap();
        let new = snapshot(dir.path());
        assert_eq!(next.fingerprint(), first.fingerprint());
        assert_eq!(new[FILES[0]], old[FILES[0]]);
        assert_eq!(new[FILES[1]], old[FILES[1]]);
        assert_ne!(new[FILES[2]], old[FILES[2]]);
    }
}

#[test]
fn renews_below_thirty_days_and_not_before() {
    let dir = new_dir();
    let mut authority = open(dir.path(), &["cloud.lan", "192.168.1.2"], 0).unwrap();
    let served = authority.identity().chain[0].clone();
    assert!(!authority.check(day(365)).unwrap());
    assert_eq!(authority.identity().chain[0], served);
    assert!(authority.check(day(367)).unwrap());
    assert_ne!(authority.identity().chain[0], served);
    assert_eq!(
        authority.identity().chain[0],
        certificate(&dir.path().join("tls/server.pem"))
    );
}

#[test]
fn a_certificate_capped_by_the_authority_is_not_reissued_daily() {
    let dir = new_dir();
    let mut authority = open(dir.path(), &["cloud.lan", "192.168.1.2"], 3629).unwrap();
    with_cert(&dir.path().join("tls/server.pem"), |c| {
        assert_eq!(c.validity().not_after.to_datetime(), day(3649));
    });
    assert!(!authority.check(day(3630)).unwrap());
    assert!(matches!(
        authority.check(day(3650)),
        Err(AuthorityError::Expired)
    ));
}

#[test]
fn a_wrong_clock_never_replaces_the_root() {
    let dir = new_dir();
    let before = snapshot(dir.path());
    assert!(matches!(
        failure(dir.path(), -2),
        AuthorityError::ClockBeforeAuthority
    ));
    assert!(matches!(failure(dir.path(), 3650), AuthorityError::Expired));
    assert_eq!(snapshot(dir.path()), before);

    let empty = tempfile::tempdir().unwrap();
    assert!(matches!(
        failure(empty.path(), -200),
        AuthorityError::ClockUnset
    ));
    assert_eq!(fs::read_dir(empty.path()).unwrap().count(), 0);

    open(dir.path(), &["cloud.lan"], 100).unwrap();
    open(dir.path(), &["cloud.lan"], 50).unwrap();
    with_cert(&dir.path().join("tls/server.pem"), |c| {
        assert_eq!(c.validity().not_before.to_datetime(), day(49));
    });
}

#[test]
fn wide_modes_are_narrowed_and_leftovers_removed() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("tls.tmp")).unwrap();
    fs::write(dir.path().join("tls.tmp/root.crt"), "half").unwrap();
    let first = open(dir.path(), &["cloud.lan"], 0).unwrap();
    assert!(first.created());
    assert!(!dir.path().join("tls.tmp").exists());

    set_mode(&dir.path().join("tls"), 0o770);
    set_mode(&dir.path().join("tls/server.pem"), 0o660);
    fs::create_dir(dir.path().join("tls.tmp")).unwrap();
    fs::write(dir.path().join("tls/server.pem.tmp"), "stale").unwrap();
    let second = open(dir.path(), &["cloud.lan"], 1).unwrap();
    assert_eq!(second.fingerprint(), first.fingerprint());
    assert_eq!(mode(&dir.path().join("tls")), 0o700);
    assert_eq!(mode(&dir.path().join("tls/server.pem")), 0o600);
    assert!(!dir.path().join("tls.tmp").exists());
    assert!(!dir.path().join("tls/server.pem.tmp").exists());
}

#[test]
fn an_incomplete_chain_stops_the_start_and_stays_untouched() {
    let empty = tempfile::tempdir().unwrap();
    fs::create_dir(empty.path().join("tls")).unwrap();
    assert!(matches!(
        failure(empty.path(), 0),
        AuthorityError::Missing(_)
    ));
    assert_eq!(snapshot(empty.path()).len(), 0);

    let other = new_dir();
    for name in FILES {
        for damage in ["delete", "truncate", "unreadable", "swap"] {
            let dir = new_dir();
            let path = dir.path().join(name);
            match damage {
                "delete" => fs::remove_file(&path).unwrap(),
                "truncate" => {
                    let bytes = fs::read(&path).unwrap();
                    fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
                }
                "unreadable" => set_mode(&path, 0o000),
                _ => drop(fs::copy(other.path().join(name), &path).unwrap()),
            }
            let before = snapshot(dir.path());
            let error = failure(dir.path(), 1);
            let text = format!("{error} {error:?}");
            match damage {
                "delete" => assert!(matches!(error, AuthorityError::Missing(_)), "{text}"),
                "unreadable" => assert!(matches!(error, AuthorityError::Io { .. }), "{text}"),
                "truncate" => assert!(matches!(error, AuthorityError::Damaged(_)), "{text}"),
                _ => assert!(matches!(error, AuthorityError::Mismatch(_)), "{text}"),
            }
            // A foreign root shows up as the intermediate failing against it.
            let blamed = if damage == "swap" && name == FILES[0] {
                "intermediate.pem"
            } else {
                name.trim_start_matches("tls/")
            };
            assert!(text.contains(blamed), "{name} {damage}: {text}");
            assert!(!text.contains("PRIVATE KEY"), "{text}");
            for key in before
                .values()
                .flat_map(|b| keys(&String::from_utf8_lossy(b)))
            {
                assert!(key.lines().all(|line| !text.contains(line)), "{text}");
            }
            assert_eq!(snapshot(dir.path()), before, "{name} {damage}");
        }
    }
}

#[test]
fn a_key_from_another_chain_is_a_mismatch() {
    let other = new_dir();
    for name in &FILES[1..] {
        let dir = new_dir();
        let path = dir.path().join(name);
        let own = fs::read_to_string(&path).unwrap();
        let foreign = fs::read_to_string(other.path().join(name)).unwrap();
        let key_at = |text: &str| text.find("-----BEGIN PRIVATE KEY").unwrap();
        let spliced = format!("{}{}", &own[..key_at(&own)], &foreign[key_at(&foreign)..]);
        fs::write(&path, spliced).unwrap();
        assert!(matches!(
            failure(dir.path(), 1),
            AuthorityError::Mismatch(_)
        ));
    }
}

#[test]
fn a_failed_renewal_keeps_the_current_certificate() {
    let dir = new_dir();
    let mut authority = open(dir.path(), &["cloud.lan", "192.168.1.2"], 0).unwrap();
    let served = authority.identity().chain[0].clone();
    let before = snapshot(dir.path());
    set_mode(&dir.path().join("tls"), 0o500);
    let result = authority.check(day(380));
    set_mode(&dir.path().join("tls"), 0o700);
    assert!(matches!(result, Err(AuthorityError::Io { .. })));
    assert_eq!(authority.identity().chain[0], served);
    assert_eq!(snapshot(dir.path()), before);
    assert!(authority.check(day(381)).unwrap());
}

#[test]
fn a_damaged_key_stops_the_start_without_showing_it() {
    for name in &FILES[1..] {
        for damage in ["cut", "line removed"] {
            let dir = new_dir();
            let path = dir.path().join(name);
            let own = fs::read_to_string(&path).unwrap();
            let secret = keys(&own).remove(0);
            let lines: Vec<&str> = secret.lines().collect();
            let broken = match damage {
                "cut" => own[..own.find(lines[1]).unwrap() + 10].to_string(),
                _ => own.replace(&format!("{}\n", lines[1]), ""),
            };
            assert_ne!(broken, own);
            fs::write(&path, broken).unwrap();
            let before = snapshot(dir.path());

            let error = failure(dir.path(), 1);
            let text = format!("{error} {error:?}");
            assert!(matches!(error, AuthorityError::Damaged(_)), "{text}");
            assert!(text.contains(name.trim_start_matches("tls/")), "{text}");
            assert!(lines.iter().all(|line| !text.contains(line)), "{text}");
            assert_eq!(snapshot(dir.path()), before, "{name} {damage}");
        }
    }
}

/// The error of a request to `host`, answered by a server holding `identity`.
async fn request(root: &CertificateDer<'static>, identity: ServerIdentity, host: &str) -> String {
    let tcp = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .unwrap();
    let addr = tcp.local_addr().unwrap();
    let (_config, receiver) = watch::channel(server_config(&identity).unwrap());
    let shutdown = CancellationToken::new();
    let router = Router::new().route("/", get(|| async { "ok" }));
    let listener = TlsListener::new(tcp, receiver, TlsLimits::default());
    let server = tokio::spawn(serve_tls(listener, router, shutdown.clone()));
    let client = agent(root, addr);
    let url = format!("https://{host}:{}/", addr.port());
    let result = tokio::task::spawn_blocking(move || {
        client
            .get(&url)
            .call()
            .and_then(|mut r| r.body_mut().read_to_string())
    })
    .await
    .unwrap();
    shutdown.cancel();
    server.await.unwrap().unwrap();
    match result {
        Ok(body) => body,
        Err(error) => error.to_string(),
    }
}

/// A server certificate for `names`, signed by the intermediate of `pem`.
fn signed_by(pem: &str, names: &[&str]) -> ServerIdentity {
    let intermediate = CertificateDer::from_pem_slice(pem.as_bytes()).unwrap();
    let ca_key =
        KeyPair::try_from(&PrivateKeyDer::from_pem_slice(pem.as_bytes()).unwrap()).unwrap();
    let issuer = Issuer::from_ca_cert_der(&intermediate, ca_key).unwrap();
    let key = KeyPair::generate().unwrap();
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    let mut params = CertificateParams::new(names).unwrap();
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let cert = params.signed_by(&key, &issuer).unwrap();
    ServerIdentity {
        chain: vec![cert.der().clone(), intermediate],
        key: PrivateKeyDer::try_from(key.serialize_der()).unwrap(),
    }
}

// These use the real clock, which is what the client verifies against.
#[tokio::test]
async fn a_client_accepts_the_chain_for_private_hosts_only() {
    let dir = tempfile::tempdir().unwrap();
    // Both edges of every range and one name per suffix.
    let names = [
        "10.0.0.0",
        "10.255.255.255",
        "172.16.0.0",
        "172.31.255.255",
        "192.168.0.0",
        "192.168.255.255",
        "100.64.0.0",
        "100.127.255.255",
        "127.0.0.0",
        "127.255.255.255",
        "::1",
        "cloud.lan",
        "a.home.arpa",
        "nas.local",
        "x.internal",
    ];
    let open = || {
        CertificateAuthority::open(dir.path(), &hosts(&names), OffsetDateTime::now_utc()).unwrap()
    };
    let root = certificate(&{
        open();
        dir.path().join("tls/root.crt")
    });
    for name in names {
        let host = if name.contains(':') {
            format!("[{name}]")
        } else {
            name.to_string()
        };
        let authority = open();
        let identity = ServerIdentity {
            chain: authority.identity().chain.clone(),
            key: authority.identity().key.clone_key(),
        };
        assert_eq!(request(&root, identity, &host).await, "ok", "{host}");
    }

    let pem = fs::read_to_string(dir.path().join("tls/intermediate.pem")).unwrap();
    let other = request(&root, signed_by(&pem, &names), "192.168.1.3").await;
    assert!(other.contains("not valid for name"), "{other}");
    for (names, host) in [
        (&["8.8.8.8"][..], "8.8.8.8"),
        (&["2001:4860:4860::8888"], "[2001:4860:4860::8888]"),
        (&["example.com"], "example.com"),
        (&["cloud.lan", "example.com"], "cloud.lan"),
    ] {
        let error = request(&root, signed_by(&pem, names), host).await;
        assert!(error.contains("NameConstraintViolation"), "{host}: {error}");
    }
}

#[tokio::test]
async fn without_the_name_limit_the_mix_would_pass() {
    let ca = |path_len| {
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(path_len));
        params
    };
    let root_key = KeyPair::generate().unwrap();
    let root = ca(1).self_signed(&root_key).unwrap();
    let key = KeyPair::generate().unwrap();
    let intermediate = ca(0)
        .signed_by(&key, &Issuer::new(ca(1), root_key))
        .unwrap();
    let pem = format!("{}{}", intermediate.pem(), key.serialize_pem());
    let identity = signed_by(&pem, &["cloud.lan", "example.com"]);
    assert_eq!(request(root.der(), identity, "cloud.lan").await, "ok");
}
