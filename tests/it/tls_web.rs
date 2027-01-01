#![cfg(unix)]

use hippocampus::services::SESSION_TTL;
use serde_json::json;

use crate::common::engines::SqliteEngine;
use crate::common::tls::{TlsCloud, spawn_tls_web};
use crate::common::web::{JSON, WebReply, login_with, same_origin, web_request};
use crate::common::{TestCloud, spawn_cloud_on};

const BASE: &str = "https://cloud.lan";
const NAME: &str = "__Host-hippocampus_session";
const NEW_PASSWORD: &str = "alder-harbor-bea-0002";

async fn setup() -> (tempfile::TempDir, TestCloud, TlsCloud) {
    let dir = tempfile::tempdir().unwrap();
    let engine = SqliteEngine(tempfile::tempdir().unwrap());
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let tls = spawn_tls_web(&cloud).await;
    (dir, cloud, tls)
}

async fn login_from(tls: &TlsCloud, base: &str, password: &str) -> WebReply {
    let body = json!({ "password": password }).to_string();
    let headers = [("Origin", base), ("Content-Type", JSON)];
    let url = format!("{base}/api/session");
    tls.request("POST", &url, &headers, Some(&body)).await
}

async fn login(tls: &TlsCloud, password: &str) -> String {
    let reply = login_from(tls, BASE, password).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.cookie_pair()
}

async fn session_status(tls: &TlsCloud, cookie: &str) -> u16 {
    let url = format!("{BASE}/api/session");
    tls.request("GET", &url, &[("Cookie", cookie)], None)
        .await
        .status
}

async fn logout(tls: &TlsCloud, cookie: &str) -> WebReply {
    let url = format!("{BASE}/api/session");
    let headers = [("Origin", BASE), ("Cookie", cookie)];
    tls.request("DELETE", &url, &headers, None).await
}

fn token(pair: &str) -> &str {
    pair.split_once('=').unwrap().1
}

#[tokio::test]
async fn the_session_cookie_is_secure_and_logout_clears_it() {
    let (_dir, cloud, tls) = setup().await;
    let reply = login_from(&tls, BASE, &cloud.password).await;
    let cookie = reply.cookie_pair();
    let value = token(&cookie);
    let ttl = SESSION_TTL.as_secs();
    let expected =
        format!("{NAME}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={ttl}; Secure");
    assert_eq!(reply.header("set-cookie"), Some(expected.as_str()));
    assert_eq!(session_status(&tls, &cookie).await, 200);

    let reply = logout(&tls, &cookie).await;
    assert_eq!(reply.status, 204);
    let cleared = format!("{NAME}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0; Secure");
    assert_eq!(reply.header("set-cookie"), Some(cleared.as_str()));
    assert_eq!(session_status(&tls, &cookie).await, 401);
}

#[tokio::test]
async fn a_settings_action_keeps_only_the_current_session() {
    let (_dir, cloud, tls) = setup().await;
    let cookie = login(&tls, &cloud.password).await;
    let other = login(&tls, &cloud.password).await;
    let body = json!({"current": cloud.password, "new": NEW_PASSWORD}).to_string();
    let url = format!("{BASE}/api/settings/password");
    let headers = [
        ("Origin", BASE),
        ("Cookie", cookie.as_str()),
        ("Content-Type", JSON),
    ];
    let reply = tls.request("POST", &url, &headers, Some(&body)).await;
    assert_eq!(reply.status, 204, "{}", reply.text());
    assert_eq!(session_status(&tls, &cookie).await, 200);
    assert_eq!(session_status(&tls, &other).await, 401);
}

#[tokio::test]
async fn the_plain_cookie_name_is_ignored() {
    let (_dir, cloud, tls) = setup().await;
    let cookie = login(&tls, &cloud.password).await;
    let plain = format!("hippocampus_session={}", token(&cookie));
    assert_eq!(session_status(&tls, &plain).await, 401);
    let wrong = format!("{NAME}=hps_{}; {plain}", "0".repeat(64));
    assert_eq!(session_status(&tls, &wrong).await, 401);
    assert_eq!(logout(&tls, &plain).await.status, 204);
    assert_eq!(session_status(&tls, &cookie).await, 200);
}

#[tokio::test]
async fn unsafe_methods_need_the_https_origin() {
    let (_dir, cloud, tls) = setup().await;
    let cookie = login(&tls, &cloud.password).await;
    let url = format!("{BASE}/api/session");
    let body = json!({ "password": cloud.password }).to_string();
    let refused = [
        Some("http://cloud.lan"),
        Some("https://other.lan"),
        Some("https://cloud.lan:1"),
        Some("null"),
        None,
    ];
    for method in ["POST", "DELETE"] {
        for origin in refused {
            for forwarded in [None, Some("http")] {
                let mut headers = vec![("Cookie", cookie.as_str()), ("Content-Type", JSON)];
                headers.extend(origin.map(|o| ("Origin", o)));
                headers.extend(forwarded.map(|p| ("X-Forwarded-Proto", p)));
                let reply = tls.request(method, &url, &headers, Some(&body)).await;
                assert_eq!(reply.status, 403, "{method} {origin:?} {forwarded:?}");
            }
        }
    }
    assert_eq!(session_status(&tls, &cookie).await, 200);
    let forwarded = [
        ("Origin", BASE),
        ("X-Forwarded-Proto", "http"),
        ("Content-Type", JSON),
    ];
    let reply = tls.request("POST", &url, &forwarded, Some(&body)).await;
    assert_eq!(reply.status, 200);
    let reply = tls.request("DELETE", &url, &forwarded, None).await;
    assert_eq!(reply.status, 204);
    // The other form of `Host`, with the port.
    let explicit = format!("{BASE}:{}", tls.port);
    assert_eq!(
        login_from(&tls, &explicit, &cloud.password).await.status,
        200
    );
}

#[tokio::test]
async fn no_answer_asks_for_hsts() {
    let (_dir, _cloud, tls) = setup().await;
    for (path, status) in [("/login", 200), ("/api/session", 401), ("/v1/nothing", 404)] {
        let url = format!("{BASE}{path}");
        let reply = tls.request("GET", &url, &[], None).await;
        assert_eq!(reply.status, status, "{path}");
        assert_eq!(reply.header("strict-transport-security"), None);
        let csp = reply.header("content-security-policy").unwrap_or_default();
        assert!(!csp.contains("upgrade-insecure-requests"));
    }
}

#[tokio::test]
async fn without_tls_the_cookie_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let engine = SqliteEngine(tempfile::tempdir().unwrap());
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let reply = login_with(cloud.addr, &cloud.password).await;
    let cookie = reply.cookie_pair();
    let value = token(&cookie);
    let ttl = SESSION_TTL.as_secs();
    let expected =
        format!("hippocampus_session={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={ttl}");
    assert_eq!(reply.header("set-cookie"), Some(expected.as_str()));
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
    assert_eq!(
        reply.header("set-cookie"),
        Some("hippocampus_session=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0")
    );
}
