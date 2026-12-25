use crate::common;

use std::net::IpAddr;

use common::{call, raw_request, spawn_service_with, text_of, try_mcp_client};
use hippocampus::api::auth::{Access, TokenDigest, generate_token};
use tempfile::TempDir;

fn tokened(token: &str) -> impl FnOnce(u16) -> Access {
    let digest = TokenDigest::of(token);
    move |port| Access {
        token: Some(digest),
        ..Access::loopback(port)
    }
}

fn bound(token: &str, bind: &str) -> impl FnOnce(u16) -> Access {
    let digest = TokenDigest::of(token);
    let bind: IpAddr = bind.parse().unwrap();
    move |port| Access {
        port,
        bind,
        token: Some(digest),
    }
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

#[tokio::test]
async fn bearer_gate_on_the_wire() {
    let token = generate_token().unwrap();
    let dir = TempDir::new().unwrap();
    let svc = spawn_service_with(dir.path(), tokened(&token)).await;
    let host = format!("127.0.0.1:{}", svc.port);
    let h = Some(host.as_str());

    let (status, head, body) = raw_request(svc.addr, h, None, None).await;
    assert_eq!(status, 401);
    assert!(
        head.to_ascii_lowercase()
            .contains("www-authenticate: bearer")
    );
    assert!(body.starts_with("unauthorized:"), "{body}");

    for wrong in [
        "Bearer wrong".to_owned(),
        format!("Basic {token}"),
        token.clone(),
    ] {
        let (status, _, _) = raw_request(svc.addr, h, None, Some(&wrong)).await;
        assert_eq!(status, 401, "{wrong}");
    }
    let (status, _, _) = raw_request(svc.addr, h, None, Some(&bearer(&token))).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn guard_runs_before_the_token_check() {
    let token = generate_token().unwrap();
    let dir = TempDir::new().unwrap();
    let svc = spawn_service_with(dir.path(), tokened(&token)).await;
    let auth = bearer(&token);
    let host = format!("127.0.0.1:{}", svc.port);

    let (status, _, body) = raw_request(svc.addr, Some("evil.com"), None, Some(&auth)).await;
    assert_eq!(
        (status, body.as_str()),
        (403, "forbidden: host not allowed")
    );
    let (status, _, _) = raw_request(svc.addr, Some("evil.com"), None, None).await;
    assert_eq!(status, 403);
    let (status, _, body) =
        raw_request(svc.addr, Some(&host), Some("http://evil.com"), Some(&auth)).await;
    assert_eq!(
        (status, body.as_str()),
        (403, "forbidden: origin not allowed")
    );
}

#[tokio::test]
async fn rmcp_client_needs_the_token() {
    let token = generate_token().unwrap();
    let dir = TempDir::new().unwrap();
    let svc = spawn_service_with(dir.path(), tokened(&token)).await;

    assert!(try_mcp_client(svc.addr, "anon", None).await.is_err());
    assert!(
        try_mcp_client(svc.addr, "wrong", Some("wrong"))
            .await
            .is_err()
    );

    let client = try_mcp_client(svc.addr, "authed", Some(&token))
        .await
        .unwrap();
    assert_eq!(client.list_all_tools().await.unwrap().len(), 5);
    let brief = call(&client, "brief", serde_json::json!({})).await;
    assert_eq!(brief.is_error, Some(false), "{}", text_of(&brief));
}

#[tokio::test]
async fn specific_bind_allows_only_its_ip_literal() {
    let token = generate_token().unwrap();
    let auth = bearer(&token);
    let dir = TempDir::new().unwrap();
    let svc = spawn_service_with(dir.path(), |port| bound(&token, "192.0.2.10")(port)).await;
    let p = svc.port;
    let status = |host: String, origin: Option<String>| {
        let auth = auth.clone();
        async move {
            raw_request(svc.addr, Some(&host), origin.as_deref(), Some(&auth))
                .await
                .0
        }
    };
    assert_eq!(status(format!("192.0.2.10:{p}"), None).await, 200);
    assert_eq!(status(format!("198.51.100.1:{p}"), None).await, 403);
    assert_eq!(status(format!("evil.com:{p}"), None).await, 403);
    assert_eq!(status(format!("localhost:{p}"), None).await, 200);
    let origin = Some(format!("http://192.0.2.10:{p}"));
    assert_eq!(status(format!("192.0.2.10:{p}"), origin).await, 200);
    let foreign = Some("http://198.51.100.1".to_owned());
    assert_eq!(status(format!("192.0.2.10:{p}"), foreign).await, 403);
}

#[tokio::test]
async fn unspecified_bind_allows_any_ip_literal_but_no_names() {
    let token = generate_token().unwrap();
    let auth = bearer(&token);
    let dir = TempDir::new().unwrap();
    let svc = spawn_service_with(dir.path(), bound(&token, "0.0.0.0")).await;
    let p = svc.port;
    for (host, expected) in [
        (format!("198.51.100.1:{p}"), 200),
        (format!("[2001:db8::1]:{p}"), 200),
        (format!("localhost:{p}"), 200),
        (format!("evil.com:{p}"), 403),
        ("198.51.100.1".to_owned(), 403),
    ] {
        let (status, _, _) = raw_request(svc.addr, Some(&host), None, Some(&auth)).await;
        assert_eq!(status, expected, "host {host}");
    }
}

#[tokio::test]
async fn loopback_bind_keeps_other_ip_literals_out() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service_with(dir.path(), Access::loopback).await;
    let (status, _, _) = raw_request(
        svc.addr,
        Some(&format!("192.0.2.10:{}", svc.port)),
        None,
        None,
    )
    .await;
    assert_eq!(status, 403);
}
