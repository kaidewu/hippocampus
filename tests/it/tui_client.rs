use crate::common;

use std::net::SocketAddr;

use common::{call, mcp_client, spawn_service, spawn_service_with};
use hippocampus::api::auth::{Access, TokenDigest, generate_token};
use hippocampus::cli::tui::client::{ClientError, Rejection, SearchQuery, ServiceClient};
use hippocampus::schemas::{CONFIG_V, ConfigSet, SettingKey};
use serde_json::json;
use tempfile::TempDir;
use tokio::net::TcpListener;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.unwrap()
}

fn client(addr: SocketAddr, token: Option<&str>) -> ServiceClient {
    ServiceClient::new(addr, token.map(str::to_owned))
}

#[tokio::test]
async fn status_ok_decodes() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let status = blocking(move || client(svc.addr, None).status())
        .await
        .unwrap();
    assert!(!status.linked);
    assert_eq!(status.pending, 0);
}

#[tokio::test]
async fn down_when_port_closed() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let result = blocking(move || client(addr, None).status()).await;
    assert_eq!(result.unwrap_err(), ClientError::Down);
}

#[tokio::test]
async fn unauthorized_on_wrong_token() {
    let token = generate_token().unwrap();
    let digest = TokenDigest::of(&token);
    let dir = TempDir::new().unwrap();
    let svc = spawn_service_with(dir.path(), |port| Access {
        token: Some(digest),
        ..Access::loopback(port)
    })
    .await;
    let addr = svc.addr;
    let wrong = blocking(move || client(addr, Some("hpl_wrong")).status()).await;
    assert_eq!(wrong.unwrap_err(), ClientError::Unauthorized);
    let right = blocking(move || client(addr, Some(&token)).status()).await;
    assert!(right.is_ok());
}

#[tokio::test]
async fn too_old_on_bare_404() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, axum::Router::new()).await });
    let result = blocking(move || client(addr, None).config()).await;
    assert_eq!(result.unwrap_err(), ClientError::TooOld);
}

#[tokio::test]
async fn rejected_carries_code() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let set = ConfigSet {
        v: CONFIG_V,
        key: SettingKey::Timezone,
        value: "europe/madrid".into(),
    };
    let result = blocking(move || client(svc.addr, None).set_config(&set)).await;
    let expected = Rejection {
        status: 422,
        code: "unknown_timezone".into(),
    };
    assert_eq!(result.unwrap_err(), ClientError::Rejected(expected));
}

#[tokio::test]
async fn query_text_percent_encoded() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let mcp = mcp_client(svc.addr, "invented-cli").await;
    let saved = call(
        &mcp,
        "remember",
        json!({"text": "Invented beach day: kite & cometa/ñ flew high."}),
    )
    .await;
    assert_eq!(saved.is_error, Some(false), "{saved:?}");
    let query = SearchQuery {
        q: "kite & cometa/ñ".into(),
        node_type: None,
    };
    let found = blocking(move || client(svc.addr, None).search(&query))
        .await
        .unwrap();
    assert!(found.docs.iter().any(|d| d.excerpt.contains("cometa")));
}
