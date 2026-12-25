use crate::common;

use common::{raw_post, spawn_service};
use tempfile::TempDir;

const HOST_BODY: &str = "forbidden: host not allowed";
const ORIGIN_BODY: &str = "forbidden: origin not allowed";

#[tokio::test]
async fn guard_allows_loopback_hosts_and_matching_origin() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let p = svc.port;
    for host in [
        format!("127.0.0.1:{p}"),
        format!("localhost:{p}"),
        format!("[::1]:{p}"),
    ] {
        let (status, _) = raw_post(svc.addr, Some(&host), None).await;
        assert_eq!(status, 200, "host {host}");
    }
    let origin = format!("http://localhost:{p}");
    let (status, _) = raw_post(svc.addr, Some(&format!("127.0.0.1:{p}")), Some(&origin)).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn guard_rejects_bad_host() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let p = svc.port;
    let cases = [
        Some("evil.com".to_owned()),
        Some(format!("127.0.0.1:{}", p + 1)),
        Some("localhost".to_owned()),
        None,
    ];
    for host in cases {
        let (status, body) = raw_post(svc.addr, host.as_deref(), None).await;
        assert_eq!((status, body.as_str()), (403, HOST_BODY), "host {host:?}");
    }
}

#[tokio::test]
async fn guard_rejects_bad_origin() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let p = svc.port;
    let host = format!("127.0.0.1:{p}");
    let cases = [
        "http://evil.com".to_owned(),
        "null".to_owned(),
        format!("http://localhost:{}", p + 1),
    ];
    for origin in cases {
        let (status, body) = raw_post(svc.addr, Some(&host), Some(&origin)).await;
        assert_eq!(
            (status, body.as_str()),
            (403, ORIGIN_BODY),
            "origin {origin}"
        );
    }
}
