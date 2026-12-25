use crate::common;

use std::net::SocketAddr;
use std::sync::Arc;

use common::web::{JSON, get, login, login_with, same_origin, web_request};
use common::{TestCloud, both_clouds, http_bytes, spawn_cloud};
use hippocampus::api;
use hippocampus::api::web::{self, WebAssets};
use hippocampus::schemas::SessionInfo;
use hippocampus::services::{LibraryService, RecallService, SemanticService, SessionService};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";

async fn login_sets_cookie_flags(cloud: TestCloud) {
    let reply = login_with(cloud.addr, &cloud.password).await;
    assert_eq!(reply.status, 200);
    let info: SessionInfo = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(info.expires_in_secs, 604800);
    let set = reply.header("set-cookie").unwrap();
    for part in ["HttpOnly", "SameSite=Strict", "Path=/", "Max-Age=604800"] {
        assert!(set.contains(part), "{set}");
    }
    assert!(!set.contains("Secure"), "{set}");
    assert!(set.starts_with("hippocampus_session=hps_"));
}
both_clouds!(
    login_sets_cookie_flags,
    login_sets_cookie_flags_sqlite,
    login_sets_cookie_flags_pg
);

async fn five_wrong_then_sixth_locked(cloud: TestCloud) {
    for _ in 0..5 {
        assert_eq!(login_with(cloud.addr, "wrong-invented").await.status, 401);
    }
    let reply = login_with(cloud.addr, &cloud.password).await;
    assert_eq!(reply.status, 429);
    let retry: u64 = reply.header("retry-after").unwrap().parse().unwrap();
    assert!((1..=30).contains(&retry));
    assert_eq!(reply.error().error, "locked");
}
both_clouds!(
    five_wrong_then_sixth_locked,
    five_wrong_then_sixth_locked_sqlite,
    five_wrong_then_sixth_locked_pg
);

#[tokio::test]
async fn link_and_login_share_lockout() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    for _ in 0..3 {
        let body = json!({"password": "wrong-invented", "name": "laptop"}).to_string();
        let reply = web_request(
            cloud.addr,
            "POST",
            "/v1/link",
            None,
            None,
            Some(JSON),
            Some(&body),
        )
        .await;
        assert_eq!(reply.status, 401);
    }
    for _ in 0..2 {
        assert_eq!(login_with(cloud.addr, "wrong-invented").await.status, 401);
    }
    assert_eq!(login_with(cloud.addr, &cloud.password).await.status, 429);
}

async fn session_get_requires_valid_cookie(cloud: TestCloud) {
    assert_eq!(get(cloud.addr, "/api/session", None).await.status, 401);
    let garbage = "hippocampus_session=garbage";
    assert_eq!(
        get(cloud.addr, "/api/session", Some(garbage)).await.status,
        401
    );
    let cookie = login(&cloud).await;
    let reply = get(cloud.addr, "/api/session", Some(&cookie)).await;
    assert_eq!(reply.status, 200);
    let info: SessionInfo = serde_json::from_slice(&reply.body).unwrap();
    assert!(info.expires_in_secs > 604000 && info.expires_in_secs <= 604800);
}
both_clouds!(
    session_get_requires_valid_cookie,
    session_get_requires_valid_cookie_sqlite,
    session_get_requires_valid_cookie_pg
);

async fn logout_revokes_server_side(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let origin = same_origin(cloud.addr);
    let reply = web_request(
        cloud.addr,
        "DELETE",
        "/api/session",
        Some(&cookie),
        Some(&origin),
        None,
        None,
    )
    .await;
    assert_eq!(reply.status, 204);
    assert!(reply.header("set-cookie").unwrap().contains("Max-Age=0"));
    assert_eq!(
        get(cloud.addr, "/api/session", Some(&cookie)).await.status,
        401
    );
}
both_clouds!(
    logout_revokes_server_side,
    logout_revokes_server_side_sqlite,
    logout_revokes_server_side_pg
);

#[tokio::test]
async fn unsafe_api_needs_same_origin() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let addr = cloud.addr;
    let body = json!({ "password": cloud.password }).to_string();
    let post = |origin: Option<String>| {
        let body = body.clone();
        async move {
            web_request(
                addr,
                "POST",
                "/api/session",
                None,
                origin.as_deref(),
                Some(JSON),
                Some(&body),
            )
            .await
        }
    };
    assert_eq!(post(None).await.status, 403);
    assert_eq!(post(Some("http://evil.test".into())).await.status, 403);
    let cookie = login(&cloud).await;
    let evil = Some("http://evil.test");
    let reply = web_request(
        addr,
        "DELETE",
        "/api/session",
        Some(&cookie),
        evil,
        None,
        None,
    )
    .await;
    assert_eq!(reply.status, 403);
    assert_eq!(get(addr, "/api/session", Some(&cookie)).await.status, 200);
    let origin = same_origin(addr);
    let reply = web_request(
        addr,
        "DELETE",
        "/api/session",
        Some(&cookie),
        Some(&origin),
        None,
        None,
    )
    .await;
    assert_eq!(reply.status, 204);
}

#[tokio::test]
async fn form_body_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let origin = same_origin(cloud.addr);
    let body = format!("password={}", cloud.password);
    let reply = web_request(
        cloud.addr,
        "POST",
        "/api/session",
        None,
        Some(&origin),
        Some("application/x-www-form-urlencoded"),
        Some(&body),
    )
    .await;
    assert_eq!(reply.status, 400);
}

#[tokio::test]
async fn page_without_session_redirects() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let reply = get(cloud.addr, "/search", None).await;
    assert_eq!(reply.status, 303);
    assert_eq!(reply.header("location"), Some("/login?next=%2Fsearch"));
    let reply = get(cloud.addr, "/library?t=Person", None).await;
    assert_eq!(reply.status, 303);
    assert_eq!(
        reply.header("location"),
        Some("/login?next=%2Flibrary%3Ft%3DPerson")
    );
}

#[tokio::test]
async fn page_with_session_serves_index() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let cookie = login(&cloud).await;
    let reply = get(cloud.addr, "/search", Some(&cookie)).await;
    assert_eq!(reply.status, 200);
    assert!(
        reply
            .header("content-type")
            .unwrap()
            .starts_with("text/html")
    );
    assert_eq!(reply.header("content-security-policy"), Some(CSP));
    assert_eq!(reply.header("x-content-type-options"), Some("nosniff"));
    assert_eq!(reply.header("referrer-policy"), Some("no-referrer"));
    assert_eq!(reply.header("cache-control"), Some("no-cache"));
    assert!(reply.text().contains("fixture"));
}

#[tokio::test]
async fn login_page_and_assets_public() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let login = get(cloud.addr, "/login", None).await;
    assert_eq!(login.status, 200);
    assert!(
        login
            .header("content-type")
            .unwrap()
            .starts_with("text/html")
    );
    let asset = get(cloud.addr, "/assets/app-0a1b2c3d.js", None).await;
    assert_eq!(asset.status, 200);
    assert_eq!(asset.header("content-type"), Some("text/javascript"));
    assert!(asset.header("cache-control").unwrap().contains("immutable"));
}

#[tokio::test]
async fn unknown_api_is_json_404() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let cookie = login(&cloud).await;
    let reply = get(cloud.addr, "/api/nope", Some(&cookie)).await;
    assert_eq!(reply.status, 404);
    assert_eq!(reply.error().error, "not_found");
    assert_eq!(get(cloud.addr, "/api/nope", None).await.status, 401);
}

#[tokio::test]
async fn unknown_v1_is_404_not_redirect() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    assert_eq!(get(cloud.addr, "/v1/nope", None).await.status, 404);
}

#[tokio::test]
async fn post_to_page_404() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let cookie = login(&cloud).await;
    let origin = same_origin(cloud.addr);
    let reply = web_request(
        cloud.addr,
        "POST",
        "/search",
        Some(&cookie),
        Some(&origin),
        Some(JSON),
        Some("{}"),
    )
    .await;
    assert_eq!(reply.status, 404);
}

#[tokio::test]
async fn credential_separation() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let body = json!({"password": cloud.password, "name": "laptop"}).to_string();
    let linked = web_request(
        cloud.addr,
        "POST",
        "/v1/link",
        None,
        None,
        Some(JSON),
        Some(&body),
    )
    .await;
    assert_eq!(linked.status, 200);
    let token = serde_json::from_slice::<hippocampus::schemas::LinkResponse>(&linked.body)
        .unwrap()
        .token;
    let reply = http_bytes(cloud.addr, "GET", "/api/session", Some(&token), None, None).await;
    assert_eq!(reply.status, 401);
    let cookie = login(&cloud).await;
    assert_eq!(
        get(cloud.addr, "/v1/changes?after=0", Some(&cookie))
            .await
            .status,
        401
    );
    let reply = web_request(
        cloud.addr,
        "POST",
        "/mcp",
        Some(&cookie),
        None,
        Some(JSON),
        Some("{}"),
    )
    .await;
    assert_eq!(reply.status, 401);
}

#[tokio::test]
async fn device_routes_still_reject_origin() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let body = json!({"password": cloud.password, "name": "laptop"}).to_string();
    let reply = web_request(
        cloud.addr,
        "POST",
        "/v1/link",
        None,
        Some("http://evil.test"),
        Some(JSON),
        Some(&body),
    )
    .await;
    assert_eq!(reply.status, 403);
}

#[tokio::test]
async fn api_responses_no_store() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    assert_eq!(
        login_with(cloud.addr, &cloud.password)
            .await
            .header("cache-control"),
        Some("no-store")
    );
    assert_eq!(
        login_with(cloud.addr, "wrong-invented")
            .await
            .header("cache-control"),
        Some("no-store")
    );
    assert_eq!(
        get(cloud.addr, "/api/session", None)
            .await
            .header("cache-control"),
        Some("no-store")
    );
}

#[tokio::test]
async fn ui_not_built_is_503() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let router = web::routes(
        cloud.auth.clone(),
        Arc::new(SessionService::new()),
        Arc::new(
            RecallService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
                .await
                .unwrap(),
        ),
        Arc::new(LibraryService::new(cloud.storage.clone())),
        WebAssets::new(|_| None),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shutdown = CancellationToken::new();
    tokio::spawn(api::serve(listener, router, shutdown.clone()));
    let page = get(addr, "/search", None).await;
    assert_eq!(page.status, 503);
    assert!(page.text().contains("pnpm -C web build"));
    assert_eq!(login_with(addr, &cloud.password).await.status, 200);
    shutdown.cancel();
}

async fn raw_get(addr: SocketAddr, path: &str) -> (u16, String) {
    use std::io::{Read, Write};
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    tokio::task::spawn_blocking(move || {
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut data = Vec::new();
        stream.read_to_end(&mut data).unwrap();
        let text = String::from_utf8_lossy(&data).into_owned();
        let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
        (status, text)
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn traversal_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    for path in [
        "/assets/../../Cargo.toml",
        "/assets/..%2f..%2fCargo.toml",
        "/assets/a\\b",
        "/../Cargo.toml",
    ] {
        let (status, text) = raw_get(cloud.addr, path).await;
        assert_eq!(status, 404, "{path}");
        assert!(!text.contains("[package]"), "{path}");
    }
}

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_WEB_DIST"]
async fn embedded_dist_serves_built_index() {
    let Some(dist) = std::env::var_os("HIPPOCAMPUS_TEST_WEB_DIST") else {
        return;
    };
    let dist = std::path::PathBuf::from(dist);
    let on_disk = std::fs::read(dist.join("index.html")).unwrap();
    let assets = WebAssets::embedded();
    assert_eq!(assets.index().unwrap().data.as_ref(), on_disk.as_slice());
    let html = String::from_utf8(on_disk).unwrap();
    let mut seen = 0;
    for part in html.split('"').filter(|p| p.starts_with("/assets/")) {
        assert!(assets.file(&part[1..]).is_some(), "{part}");
        seen += 1;
    }
    assert!(seen > 0);
}
