use crate::common;

use common::web::{JSON, WebReply, get, login, login_with, same_origin, web_request};
use common::{TestCloud, both_clouds, device_token, http, spawn_cloud_seeded};
use hippocampus::domain::change::{NodeCreate, PAYLOAD_V};
use hippocampus::domain::{Change, ChangeRecord, Hlc, NodeType};
use hippocampus::schemas::{PushRequest, WIRE_V};
use hippocampus::sync::wire;
use serde_json::{Value, json};
use uuid::Uuid;

const NEW_PASSWORD: &str = "alder-harbor-bea-0002";

fn alder_push(device: &str) -> String {
    let record = ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: device.to_owned(),
        hlc: Hlc { ms: 10, counter: 0 },
        change: Change::NodeCreate(
            Uuid::from_u128(1),
            NodeCreate {
                v: PAYLOAD_V,
                node_type: NodeType::Theme,
                name: "Alder".into(),
                summary: None,
                created_at: 1,
            },
        ),
    };
    let changes = vec![wire::encode(&record).unwrap()];
    serde_json::to_string(&PushRequest { v: WIRE_V, changes }).unwrap()
}

async fn send(
    cloud: &TestCloud,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
    body: Option<Value>,
) -> WebReply {
    let body = body.map(|b| b.to_string());
    let content_type = body.as_ref().map(|_| JSON);
    web_request(
        cloud.addr,
        method,
        path,
        cookie,
        origin,
        content_type,
        body.as_deref(),
    )
    .await
}

async fn revoke(cloud: &TestCloud, cookie: &str, id: &str) -> WebReply {
    let origin = same_origin(cloud.addr);
    let path = format!("/api/settings/devices/{id}");
    send(cloud, "DELETE", &path, Some(cookie), Some(&origin), None).await
}

async fn change(cloud: &TestCloud, cookie: &str, current: &str, new: &str) -> WebReply {
    let origin = same_origin(cloud.addr);
    let body = json!({"current": current, "new": new});
    let path = "/api/settings/password";
    send(cloud, "POST", path, Some(cookie), Some(&origin), Some(body)).await
}

async fn pull(cloud: &TestCloud, token: &str, after: i64) -> u16 {
    let path = format!("/v1/changes?after={after}");
    http(cloud.addr, &path, Some(token), None, None)
        .await
        .status
}

async fn settings_requires_session(cloud: TestCloud) {
    let reply = get(cloud.addr, "/api/settings", None).await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.error().error, "unauthorized");
    let origin = same_origin(cloud.addr);
    let id = Uuid::from_u128(7).to_string();
    let path = format!("/api/settings/devices/{id}");
    let reply = send(&cloud, "DELETE", &path, None, Some(&origin), None).await;
    assert_eq!(reply.status, 401);
    let body = json!({"current": "x", "new": NEW_PASSWORD});
    let path = "/api/settings/password";
    let reply = send(&cloud, "POST", path, None, Some(&origin), Some(body)).await;
    assert_eq!(reply.status, 401);
    assert_eq!(reply.error().error, "unauthorized");
    assert_eq!(login_with(cloud.addr, &cloud.password).await.status, 200);
}
both_clouds!(
    settings_requires_session,
    settings_requires_session_sqlite,
    settings_requires_session_pg
);

async fn settings_lists_status(cloud: TestCloud) {
    let (token_id, token) = device_token(&cloud, "laptop").await;
    let cookie = login(&cloud).await;
    let read = || async {
        let reply = get(cloud.addr, "/api/settings", Some(&cookie)).await;
        assert_eq!(reply.status, 200);
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        serde_json::from_slice::<Value>(&reply.body).unwrap()
    };
    let fresh = read().await;
    assert_eq!(fresh["password_managed"], false);
    assert_eq!(fresh["head"], 0);
    let row = &fresh["devices"][0];
    assert_eq!(row["token_id"], token_id.to_string());
    assert_eq!(row["name"], "laptop");
    assert_eq!(row["last_seen_at"], Value::Null);
    assert_eq!(row["pull_cursor"], Value::Null);
    assert_eq!(row["revoked_at"], Value::Null);

    assert_eq!(pull(&cloud, &token, 0).await, 200);
    let body = Some(alder_push("desk"));
    let pushed = http(cloud.addr, "/v1/changes", Some(&token), None, body).await;
    assert_eq!(pushed.status, 200, "{}", pushed.body);
    let head = cloud.storage.changes_head().await.unwrap();
    assert!(head >= 1);
    assert_eq!(pull(&cloud, &token, head).await, 200);

    let synced = read().await;
    let row = &synced["devices"][0];
    assert!(row["last_seen_at"].as_i64().unwrap() > 0);
    assert_eq!(row["pull_cursor"], head);
    assert_eq!(row["device_id"], "desk");
    assert_eq!(synced["head"], head);
}
both_clouds!(
    settings_lists_status,
    settings_lists_status_sqlite,
    settings_lists_status_pg
);

async fn revoke_is_immediate(cloud: TestCloud) {
    let (token_id, token) = device_token(&cloud, "laptop").await;
    let cookie = login(&cloud).await;
    assert_eq!(pull(&cloud, &token, 0).await, 200);

    let reply = revoke(&cloud, &cookie, &token_id.to_string()).await;
    assert_eq!(reply.status, 204);
    assert_eq!(pull(&cloud, &token, 0).await, 401);

    let again = revoke(&cloud, &cookie, &token_id.to_string()).await;
    assert_eq!(again.status, 409);
    assert_eq!(again.error().error, "already_revoked");
    let unknown = revoke(&cloud, &cookie, &Uuid::from_u128(9).to_string()).await;
    assert_eq!(unknown.status, 404);
    assert_eq!(unknown.error().error, "not_found");
    let malformed = revoke(&cloud, &cookie, "not-a-uuid").await;
    assert_eq!(malformed.status, 400);
    assert_eq!(malformed.error().error, "invalid");

    let listed = get(cloud.addr, "/api/settings", Some(&cookie)).await;
    let listed: Value = serde_json::from_slice(&listed.body).unwrap();
    assert!(listed["devices"][0]["revoked_at"].as_i64().unwrap() > 0);
}
both_clouds!(
    revoke_is_immediate,
    revoke_is_immediate_sqlite,
    revoke_is_immediate_pg
);

async fn foreign_or_missing_origin_403(cloud: TestCloud) {
    let (token_id, token) = device_token(&cloud, "laptop").await;
    let cookie = login(&cloud).await;
    let path = format!("/api/settings/devices/{token_id}");
    let body = json!({"current": cloud.password, "new": NEW_PASSWORD});
    for origin in [Some("http://evil.example"), None] {
        let reply = send(&cloud, "DELETE", &path, Some(&cookie), origin, None).await;
        assert_eq!(reply.status, 403, "{origin:?}");
        assert_eq!(reply.error().error, "forbidden");
        let reply = send(
            &cloud,
            "POST",
            "/api/settings/password",
            Some(&cookie),
            origin,
            Some(body.clone()),
        )
        .await;
        assert_eq!(reply.status, 403, "{origin:?}");
        assert_eq!(reply.error().error, "forbidden");
    }
    assert_eq!(pull(&cloud, &token, 0).await, 200);
    assert_eq!(login_with(cloud.addr, &cloud.password).await.status, 200);
    assert_eq!(login_with(cloud.addr, NEW_PASSWORD).await.status, 401);
}
both_clouds!(
    foreign_or_missing_origin_403,
    foreign_or_missing_origin_403_sqlite,
    foreign_or_missing_origin_403_pg
);

async fn password_change_flow(cloud: TestCloud) {
    let first = login(&cloud).await;
    let second = login(&cloud).await;

    let wrong = change(&cloud, &first, "wrong-current-password", NEW_PASSWORD).await;
    assert_eq!(wrong.status, 403);
    assert_eq!(wrong.error().error, "wrong_password");
    assert_eq!(
        get(cloud.addr, "/api/settings", Some(&first)).await.status,
        200
    );

    let short = change(&cloud, &first, &cloud.password, "short").await;
    assert_eq!(short.status, 400);
    assert_eq!(short.error().error, "invalid_password");

    let done = change(&cloud, &first, &cloud.password, NEW_PASSWORD).await;
    assert_eq!(done.status, 204);
    assert_eq!(
        get(cloud.addr, "/api/settings", Some(&first)).await.status,
        200
    );
    assert_eq!(
        get(cloud.addr, "/api/settings", Some(&second)).await.status,
        401
    );
    assert_eq!(login_with(cloud.addr, &cloud.password).await.status, 401);
    assert_eq!(login_with(cloud.addr, NEW_PASSWORD).await.status, 200);
}
both_clouds!(
    password_change_flow,
    password_change_flow_sqlite,
    password_change_flow_pg
);

async fn password_lockout_shared(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    for _ in 0..5 {
        let reply = change(&cloud, &cookie, "wrong-current-password", NEW_PASSWORD).await;
        assert_eq!(reply.status, 403);
    }
    let locked = change(&cloud, &cookie, &cloud.password, NEW_PASSWORD).await;
    assert_eq!(locked.status, 429);
    let body = locked.error();
    assert_eq!(body.error, "locked");
    assert!(body.retry_after_secs.unwrap() > 0);
    assert!(locked.header("retry-after").is_some());
    let login = login_with(cloud.addr, &cloud.password).await;
    assert_eq!(login.status, 429);
}
both_clouds!(
    password_lockout_shared,
    password_lockout_shared_sqlite,
    password_lockout_shared_pg
);

#[tokio::test]
async fn password_managed_409() {
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud_seeded(dir.path(), "abcdefghjkmnpqrstuvw").await;
    let cookie = login(&cloud).await;
    let reply = get(cloud.addr, "/api/settings", Some(&cookie)).await;
    let settings: Value = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(settings["password_managed"], true);
    let reply = change(&cloud, &cookie, &cloud.password, NEW_PASSWORD).await;
    assert_eq!(reply.status, 409);
    assert_eq!(reply.error().error, "managed");
    assert_eq!(login_with(cloud.addr, &cloud.password).await.status, 200);
}
