use crate::common;

use std::net::SocketAddr;

use common::{
    Http, call, http, http_bytes, mcp_client, spawn_cloud, spawn_service, spawn_service_with,
};
use hippocampus::api::auth::{Access, TokenDigest, generate_token};
use hippocampus::schemas::{
    ConfigSetResponse, ConfigView, DismissResponse, LibraryDoc, LibraryNode, ListPage, LosersView,
    ReadOutput, SearchResponse,
};
use serde_json::json;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const ROUTES: [&str; 7] = [
    "/v1/search?q=kite",
    "/v1/library/nodes",
    "/v1/library/documents",
    "/v1/read?handle=n:zzzzzz",
    "/v1/config",
    "/v1/persona/losers",
    "/v1/search?q=",
];

async fn seed(addr: SocketAddr) {
    let client = mcp_client(addr, "invented-cli").await;
    let long = "Invented kite log. ".repeat(1_300);
    let first = call(
        &client,
        "remember",
        json!({
            "text": "Pia Lund joined Invented Kite Club to fly a kite.",
            "entities": [{"type": "Theme", "name": "Invented Kite Club", "aliases": ["kite", "cometa"]},
                         {"type": "Person", "name": "Pia Lund"}],
            "links": [{"from": "Pia Lund", "to": "Invented Kite Club", "type": "member_of"}]
        }),
    )
    .await;
    assert_eq!(first.is_error, Some(false), "{first:?}");
    call(&client, "remember", json!({"text": long})).await;
}

fn escape(raw: &str) -> String {
    raw.bytes()
        .map(|b| match b {
            b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

async fn get(addr: SocketAddr, path: &str) -> Http {
    http(addr, path, None, None, None).await
}

async fn put(addr: SocketAddr, path: &str, body: serde_json::Value) -> Http {
    let reply = http_bytes(
        addr,
        "PUT",
        path,
        None,
        None,
        Some(body.to_string().into_bytes()),
    )
    .await;
    Http {
        status: reply.status,
        body: String::from_utf8(reply.body).unwrap(),
    }
}

async fn raw_get(addr: SocketAddr, path: &str, host: &str, origin: Option<&str>) -> u16 {
    let origin = origin
        .map(|o| format!("Origin: {o}\r\n"))
        .unwrap_or_default();
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{origin}Connection: close\r\n\r\n");
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut data = Vec::new();
    stream.read_to_end(&mut data).await.unwrap();
    let text = String::from_utf8_lossy(&data);
    text.split_whitespace().nth(1).unwrap().parse().unwrap()
}

#[tokio::test]
async fn search_returns_typed_response() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    seed(svc.addr).await;
    let reply = get(svc.addr, "/v1/search?q=kite").await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let found: SearchResponse = serde_json::from_str(&reply.body).unwrap();
    assert!(found.nodes.iter().any(|n| n.name == "Invented Kite Club"));
    assert!(!found.docs.is_empty());
}

#[tokio::test]
async fn search_invalid_params_400() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    for path in [
        "/v1/search?q=",
        "/v1/search?q=kite&bogus=1",
        "/v1/search?q=a&from=nope",
    ] {
        let reply = get(svc.addr, path).await;
        assert_eq!(reply.status, 400, "{path}");
        assert!(reply.body.contains("\"error\":\"invalid\""));
    }
}

#[tokio::test]
async fn library_nodes_and_documents_page() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    seed(svc.addr).await;
    let client = mcp_client(svc.addr, "invented-cli").await;
    for batch in 0..2 {
        let entities: Vec<_> = (0..25)
            .map(|i| json!({"type": "Theme", "name": format!("Invented Theme {batch}-{i}")}))
            .collect();
        call(&client, "remember", json!({"entities": entities})).await;
    }
    let first: ListPage<LibraryNode> =
        serde_json::from_str(&get(svc.addr, "/v1/library/nodes").await.body).unwrap();
    assert_eq!((first.total, first.items.len()), (52, 50));
    let next = first.next.expect("next cursor");
    let reply = get(
        svc.addr,
        &format!("/v1/library/nodes?after={}", escape(&next)),
    )
    .await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let second: ListPage<LibraryNode> = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(second.items.len(), 2);
    assert!(second.items.iter().all(|n| !first.items.contains(n)));
    let docs: ListPage<LibraryDoc> =
        serde_json::from_str(&get(svc.addr, "/v1/library/documents").await.body).unwrap();
    assert_eq!(docs.total, 2);
    assert_eq!(
        get(svc.addr, "/v1/library/nodes?sort=bogus").await.status,
        400
    );
}

async fn handles(addr: SocketAddr) -> (String, String) {
    let nodes: ListPage<LibraryNode> =
        serde_json::from_str(&get(addr, "/v1/library/nodes?type=Person").await.body).unwrap();
    let docs: ListPage<LibraryDoc> =
        serde_json::from_str(&get(addr, "/v1/library/documents").await.body).unwrap();
    let long = docs
        .items
        .iter()
        .find(|d| d.preview.starts_with("Invented kite log"))
        .unwrap();
    (nodes.items[0].handle.clone(), long.handle.clone())
}

#[tokio::test]
async fn read_node_and_document() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    seed(svc.addr).await;
    let (node, doc) = handles(svc.addr).await;
    let reply = get(svc.addr, &format!("/v1/read?handle={node}")).await;
    let ReadOutput::Node(card) = serde_json::from_str(&reply.body).unwrap() else {
        panic!("expected node: {}", reply.body);
    };
    assert_eq!(card.name, "Pia Lund");
    let reply = get(svc.addr, &format!("/v1/read?handle={doc}")).await;
    let ReadOutput::Document(first) = serde_json::from_str(&reply.body).unwrap() else {
        panic!("expected document");
    };
    let next = first.next_offset.expect("long document pages");
    let reply = get(svc.addr, &format!("/v1/read?handle={doc}&offset={next}")).await;
    let ReadOutput::Document(second) = serde_json::from_str(&reply.body).unwrap() else {
        panic!("expected document");
    };
    assert_eq!(second.start, next);
}

#[tokio::test]
async fn read_unknown_404_forgotten_410() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    seed(svc.addr).await;
    assert_eq!(get(svc.addr, "/v1/read?handle=n:zzzzzz").await.status, 404);
    assert_eq!(get(svc.addr, "/v1/read?handle=zz").await.status, 400);
    assert_eq!(get(svc.addr, "/v1/read").await.status, 400);
    let (node, _) = handles(svc.addr).await;
    let body = |confirm: Option<String>| {
        Some(json!({"v": 1, "handle": node, "confirm": confirm}).to_string())
    };
    let preview = http(svc.addr, "/v1/forget", None, None, body(None)).await;
    let target = serde_json::from_str::<serde_json::Value>(&preview.body).unwrap()["target_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let done = http(svc.addr, "/v1/forget", None, None, body(Some(target))).await;
    assert_eq!(done.status, 200, "{}", done.body);
    assert_eq!(
        get(svc.addr, &format!("/v1/read?handle={node}"))
            .await
            .status,
        410
    );
}

#[tokio::test]
async fn config_get_put_roundtrip() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let view: ConfigView = serde_json::from_str(&get(svc.addr, "/v1/config").await.body).unwrap();
    assert_eq!(
        (view.timezone, view.auth, view.restart_needed),
        (None, false, false)
    );
    let set = json!({"v": 1, "key": "timezone", "value": "Europe/Madrid"});
    let reply = put(svc.addr, "/v1/config", set).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let done: ConfigSetResponse = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(done.view.timezone.as_deref(), Some("Europe/Madrid"));
    assert!(done.token.is_none());
    let view: ConfigView = serde_json::from_str(&get(svc.addr, "/v1/config").await.body).unwrap();
    assert_eq!(view.timezone.as_deref(), Some("Europe/Madrid"));
    let rotate = put(
        svc.addr,
        "/v1/config",
        json!({"v": 1, "key": "local_auth", "value": "token"}),
    )
    .await;
    let rotated: ConfigSetResponse = serde_json::from_str(&rotate.body).unwrap();
    assert!(rotated.token.is_some_and(|t| t.starts_with("hpl_")));
    assert!(rotated.view.auth && rotated.view.restart_needed);
    assert!(!get(svc.addr, "/v1/config").await.body.contains("hpl_"));
}

#[tokio::test]
async fn config_invalid_timezone_422() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let reply = put(
        svc.addr,
        "/v1/config",
        json!({"v": 1, "key": "timezone", "value": "europe/madrid"}),
    )
    .await;
    assert_eq!(reply.status, 422);
    assert!(reply.body.contains("unknown_timezone"));
    assert!(!dir.path().join("config.json").exists());
    let reply = put(
        svc.addr,
        "/v1/config",
        json!({"v": 1, "key": "local_auth", "value": "x"}),
    )
    .await;
    assert_eq!(
        (reply.status, reply.body.contains("invalid_value")),
        (422, true)
    );
    let reply = put(
        svc.addr,
        "/v1/config",
        json!({"v": 2, "key": "timezone", "value": "UTC"}),
    )
    .await;
    assert_eq!(
        (reply.status, reply.body.contains("unsupported")),
        (422, true)
    );
    let reply = put(
        svc.addr,
        "/v1/config",
        json!({"v": 1, "key": "addr", "value": "x"}),
    )
    .await;
    assert_eq!(reply.status, 400);
}

#[tokio::test]
async fn token_required_on_every_new_route() {
    let token = generate_token().unwrap();
    let digest = TokenDigest::of(&token);
    let dir = TempDir::new().unwrap();
    let svc = spawn_service_with(dir.path(), |port| Access {
        token: Some(digest),
        ..Access::loopback(port)
    })
    .await;
    for path in ROUTES {
        let denied = http(svc.addr, path, None, None, None).await;
        assert_eq!(denied.status, 401, "{path}");
        let wrong = http(svc.addr, path, Some("hpl_wrong"), None, None).await;
        assert_eq!(wrong.status, 401, "{path}");
    }
    for path in &ROUTES[..6] {
        let allowed = http(svc.addr, path, Some(&token), None, None).await;
        assert!(
            matches!(allowed.status, 200 | 404),
            "{path} {}",
            allowed.status
        );
    }
    let reply = http_bytes(
        svc.addr,
        "PUT",
        "/v1/config",
        None,
        None,
        Some(b"{}".to_vec()),
    )
    .await;
    assert_eq!(reply.status, 401);
    let reply = http_bytes(
        svc.addr,
        "POST",
        "/v1/persona/losers/dismiss",
        None,
        None,
        Some(b"{}".to_vec()),
    )
    .await;
    assert_eq!(reply.status, 401);
}

#[tokio::test]
async fn foreign_host_and_origin_403() {
    let dir = TempDir::new().unwrap();
    let svc = spawn_service(dir.path()).await;
    let good = format!("127.0.0.1:{}", svc.port);
    for path in ["/v1/search?q=kite", "/v1/config"] {
        assert_eq!(
            raw_get(svc.addr, path, "evil.example", None).await,
            403,
            "{path}"
        );
        let origin = Some("http://evil.example");
        assert_eq!(raw_get(svc.addr, path, &good, origin).await, 403, "{path}");
        assert_ne!(raw_get(svc.addr, path, &good, None).await, 403, "{path}");
    }
}

#[tokio::test]
async fn new_routes_absent_on_cloud() {
    let dir = TempDir::new().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    for path in [
        "/v1/search?q=kite",
        "/v1/config",
        "/v1/read?handle=n:zzzzzz",
        "/v1/library/nodes",
    ] {
        let reply = get(cloud.addr, path).await;
        assert_ne!(reply.status, 200, "{path}");
    }
}

async fn seed_losers(dir: &std::path::Path) {
    use hippocampus::domain::change::{PAYLOAD_V, PersonaSet};
    use hippocampus::domain::{Change, ChangeRecord, Hlc, PersonaSection, persona_id};
    use hippocampus::services::{MemoryService, SemanticService};
    use hippocampus::storage::Storage;
    use hippocampus::storage::sqlite::SqliteStorage;
    let storage: std::sync::Arc<dyn Storage> =
        std::sync::Arc::new(SqliteStorage::open(&dir.join("h.db")).await.unwrap());
    let memory = MemoryService::open(storage.clone(), std::sync::Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let set = |n: u128, device: &str, ms: u64, content: &str| {
        let payload = PersonaSet {
            v: PAYLOAD_V,
            section: PersonaSection::Profile,
            content: content.into(),
            client: "claude-code".into(),
            base_rev: Hlc::ZERO.encode(),
        };
        ChangeRecord {
            change_id: uuid::Uuid::from_u128(n),
            device_id: device.into(),
            hlc: Hlc { ms, counter: 0 },
            change: Change::PersonaSet(persona_id(PersonaSection::Profile), payload),
        }
    };
    memory
        .apply(&[set(1, "dev-b", 2_000, "Invented winner text.")])
        .await
        .unwrap();
    memory
        .apply(&[set(2, "dev-a", 1_000, "Invented loser text.")])
        .await
        .unwrap();
    drop(memory);
    storage.close().await;
}

async fn dismiss(addr: SocketAddr, body: serde_json::Value) -> Http {
    let reply = http_bytes(
        addr,
        "POST",
        "/v1/persona/losers/dismiss",
        None,
        None,
        Some(body.to_string().into_bytes()),
    )
    .await;
    Http {
        status: reply.status,
        body: String::from_utf8(reply.body).unwrap(),
    }
}

#[tokio::test]
async fn losers_view_and_dismiss_http() {
    let dir = TempDir::new().unwrap();
    seed_losers(dir.path()).await;
    let svc = spawn_service(dir.path()).await;
    let view: LosersView =
        serde_json::from_str(&get(svc.addr, "/v1/persona/losers").await.body).unwrap();
    assert_eq!(view.sections.len(), 1);
    let section = &view.sections[0];
    assert_eq!(section.current.as_deref(), Some("Invented winner text."));
    let loser = &section.losers[0];
    assert_eq!(loser.content, "Invented loser text.");
    let body = |rev: &str, device: Option<&str>| match device {
        Some(d) => json!({"v": 1, "section": "profile", "rev": rev, "device": d}),
        None => json!({"v": 1, "section": "profile", "rev": rev}),
    };
    assert_eq!(dismiss(svc.addr, body(&loser.rev, None)).await.status, 400);
    assert_eq!(
        dismiss(svc.addr, body(&section.rev, Some("dev-b")))
            .await
            .status,
        404
    );
    assert_eq!(
        dismiss(svc.addr, body(&loser.rev, Some("dev-z")))
            .await
            .status,
        404
    );
    let bad_v = json!({"v": 2, "section": "profile", "rev": loser.rev, "device": loser.device});
    assert_eq!(dismiss(svc.addr, bad_v).await.status, 422);
    let ok = dismiss(svc.addr, body(&loser.rev, Some(&loser.device))).await;
    assert_eq!(ok.status, 200, "{}", ok.body);
    let done: DismissResponse = serde_json::from_str(&ok.body).unwrap();
    assert_eq!(done.remaining, 0);
    let after: LosersView =
        serde_json::from_str(&get(svc.addr, "/v1/persona/losers").await.body).unwrap();
    assert!(after.sections.is_empty());
    let again = dismiss(svc.addr, body(&loser.rev, Some(&loser.device))).await;
    assert_eq!(again.status, 200);
}
