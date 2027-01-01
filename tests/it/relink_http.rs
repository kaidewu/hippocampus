use crate::common;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::engines::{StorageAll, both_engines};
use common::web::{JSON, WebReply, login_with, web_request};
use common::{TestCloud, both_clouds, device_token, http_bytes, spawn_cloud};
use hippocampus::cli::logging::log_filter;
use hippocampus::domain::DeviceToken;
use hippocampus::schemas::{LinkResponse, RelinkRequest};
use hippocampus::services::{AuthService, LinkError, RelinkError};
use hippocampus::storage::{
    CloudAuthStore, Contact, NewToken, ReplaceOutcome, RevokeOutcome, StorageError,
    TokenReplacement, TokenRow,
};
use serde_json::json;
use tracing_subscriber::layer::SubscriberExt;
use uuid::Uuid;

const PHC: &str = "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNo";
const DEVICE: &str = "dev-a";
const WRONG: &str = "wrong-invented-password";

type Store = Arc<dyn StorageAll>;

async fn insert(store: &Store, name: &str) -> (DeviceToken, Uuid) {
    let token = DeviceToken::generate().unwrap();
    let token_id = Uuid::now_v7();
    let row = NewToken {
        token_id,
        digest: token.digest(),
        name: name.to_owned(),
        created_at: 1_000,
    };
    store.insert_token(&row).await.unwrap();
    (token, token_id)
}

fn replacement(presented: [u8; 32], device_id: &str) -> TokenReplacement {
    TokenReplacement {
        presented,
        verified_phc: PHC.to_owned(),
        device_id: device_id.to_owned(),
        token_id: Uuid::now_v7(),
        digest: DeviceToken::generate().unwrap().digest(),
        now: 2_000,
    }
}

fn row(rows: &[TokenRow], id: Uuid) -> &TokenRow {
    rows.iter().find(|r| r.token_id == id).unwrap()
}

fn active(rows: &[TokenRow]) -> Vec<Uuid> {
    let live = rows.iter().filter(|r| r.revoked_at.is_none());
    live.map(|r| r.token_id).collect()
}

async fn replaces_active_and_revoked(store: Store) {
    store.set_admin(PHC, 1).await.unwrap();
    let (token, old) = insert(&store, "laptop").await;

    let first = replacement(token.digest(), DEVICE);
    let got = store.replace_token(&first).await.unwrap();
    assert_eq!(got, ReplaceOutcome::Replaced { old });
    let rows = store.list_tokens().await.unwrap();
    assert_eq!(active(&rows), [first.token_id]);
    assert_eq!(row(&rows, old).revoked_at, Some(2_000));
    let new = row(&rows, first.token_id);
    assert_eq!(new.name, "laptop");
    assert_eq!(new.device_id.as_deref(), Some(DEVICE));

    let mut again = replacement(token.digest(), DEVICE);
    again.now = 3_000;
    let got = store.replace_token(&again).await.unwrap();
    assert_eq!(got, ReplaceOutcome::Replaced { old });
    let rows = store.list_tokens().await.unwrap();
    assert_eq!(active(&rows), [again.token_id]);
    assert_eq!(row(&rows, old).revoked_at, Some(2_000));
    assert_eq!(row(&rows, first.token_id).revoked_at, Some(3_000));
}

both_engines!(
    replaces_active_and_revoked,
    replaces_active_and_revoked_sqlite,
    replaces_active_and_revoked_pg
);

async fn refusals_and_rollback_change_nothing(store: Store) {
    store.set_admin(PHC, 1).await.unwrap();
    let (token, old) = insert(&store, "laptop").await;
    let (_, other) = insert(&store, "phone").await;
    let before = store.list_tokens().await.unwrap();

    let unknown = replacement([7; 32], DEVICE);
    let got = store.replace_token(&unknown).await.unwrap();
    assert_eq!(got, ReplaceOutcome::UnknownToken);

    let mut stale = replacement(token.digest(), DEVICE);
    stale.verified_phc = format!("{PHC}x");
    let got = store.replace_token(&stale).await.unwrap();
    assert_eq!(got, ReplaceOutcome::PasswordChanged);

    let mut clash = replacement(token.digest(), DEVICE);
    clash.token_id = other;
    assert!(store.replace_token(&clash).await.is_err());

    assert_eq!(store.list_tokens().await.unwrap(), before);
    assert_eq!(
        store.active_token(&token.digest()).await.unwrap(),
        Some(old)
    );
}

both_engines!(
    refusals_and_rollback_change_nothing,
    refusals_and_rollback_change_nothing_sqlite,
    refusals_and_rollback_change_nothing_pg
);

async fn concurrent_replacements_leave_one(store: Store) {
    store.set_admin(PHC, 1).await.unwrap();
    let (token, _) = insert(&store, "laptop").await;
    let a = replacement(token.digest(), DEVICE);
    let b = replacement(token.digest(), DEVICE);
    let (a, b) = tokio::join!(store.replace_token(&a), store.replace_token(&b));
    assert!(matches!(a.unwrap(), ReplaceOutcome::Replaced { .. }));
    assert!(matches!(b.unwrap(), ReplaceOutcome::Replaced { .. }));
    let rows = store.list_tokens().await.unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(active(&rows).len(), 1);
}

both_engines!(
    concurrent_replacements_leave_one,
    concurrent_replacements_leave_one_sqlite,
    concurrent_replacements_leave_one_pg
);

async fn post(cloud: &TestCloud, path: &str, origin: Option<&str>, body: &str) -> WebReply {
    web_request(
        cloud.addr,
        "POST",
        path,
        None,
        origin,
        Some(JSON),
        Some(body),
    )
    .await
}

fn body(password: &str, token: &str, device_id: &str) -> String {
    json!({"password": password, "token": token, "device_id": device_id}).to_string()
}

async fn relink(cloud: &TestCloud, password: &str, token: &str, device_id: &str) -> WebReply {
    post(cloud, "/v1/relink", None, &body(password, token, device_id)).await
}

async fn relinked(cloud: &TestCloud, token: &str, device_id: &str) -> LinkResponse {
    let reply = relink(cloud, &cloud.password, token, device_id).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    serde_json::from_slice(&reply.body).unwrap()
}

async fn statuses(cloud: &TestCloud, token: &str) -> [u16; 4] {
    let blob = format!("/v1/blobs/{}", "a".repeat(64));
    let calls = [
        ("POST", "/v1/changes"),
        ("GET", "/v1/changes?after=0"),
        ("GET", blob.as_str()),
        ("POST", "/mcp"),
    ];
    let mut out = [0; 4];
    for (slot, (method, path)) in out.iter_mut().zip(calls) {
        let sent = (method == "POST").then(|| b"{}".to_vec());
        *slot = http_bytes(cloud.addr, method, path, Some(token), None, sent)
            .await
            .status;
    }
    out
}

async fn assert_dead(cloud: &TestCloud, token: &str) {
    assert_eq!(statuses(cloud, token).await, [401; 4]);
}

async fn assert_alive(cloud: &TestCloud, token: &str) {
    let got = statuses(cloud, token).await;
    assert!(!got.contains(&401), "{got:?}");
}

async fn lost_answers_leave_one_token(cloud: TestCloud) {
    for pushed in [false, true] {
        let (old_id, a) = device_token(&cloud, "device").await;
        let device_id = format!("dev-{pushed}");
        if pushed {
            let contact = Contact {
                at: 5,
                pull_cursor: None,
                device_id: Some(device_id.clone()),
            };
            cloud.store.record_contact(old_id, &contact).await.unwrap();
        }
        assert_alive(&cloud, &a).await;
        let lost_b = relinked(&cloud, &a, &device_id).await;
        let lost_c = relinked(&cloud, &a, &device_id).await;
        let kept = relinked(&cloud, &a, &device_id).await;

        for dead in [&a, &lost_b.token, &lost_c.token] {
            assert_dead(&cloud, dead).await;
        }
        assert_alive(&cloud, &kept.token).await;
        let rows = cloud.store.list_tokens().await.unwrap();
        let live: Vec<_> = rows
            .iter()
            .filter(|r| r.revoked_at.is_none() && r.device_id.as_deref() == Some(&device_id))
            .map(|r| r.token_id)
            .collect();
        assert_eq!(live, [kept.token_id]);
    }
}

both_clouds!(
    lost_answers_leave_one_token,
    lost_answers_leave_one_token_sqlite,
    lost_answers_leave_one_token_pg
);

async fn same_name_keeps_the_other_device(cloud: TestCloud) {
    let (_, a) = device_token(&cloud, "device").await;
    let (_, b) = device_token(&cloud, "device").await;
    relinked(&cloud, &a, "dev-a").await;
    relinked(&cloud, &a, "dev-a").await;
    assert_alive(&cloud, &b).await;
}

both_clouds!(
    same_name_keeps_the_other_device,
    same_name_keeps_the_other_device_sqlite,
    same_name_keeps_the_other_device_pg
);

async fn wrong_password_reveals_nothing(cloud: TestCloud) {
    let (_, live) = device_token(&cloud, "laptop").await;
    let (revoked_id, revoked) = device_token(&cloud, "phone").await;
    cloud.auth.revoke(revoked_id).await.unwrap();
    let unknown = DeviceToken::generate().unwrap();
    let before = cloud.store.list_tokens().await.unwrap();

    let mut seen = Vec::new();
    for token in [live.as_str(), revoked.as_str(), unknown.expose()] {
        let mut reply = relink(&cloud, WRONG, token, DEVICE).await;
        reply.headers.remove("date");
        seen.push((reply.status, reply.headers, reply.body));
    }
    assert_eq!(seen[0].0, 401);
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[0], seen[2]);
    assert_eq!(cloud.store.list_tokens().await.unwrap(), before);

    let reply = relink(&cloud, &cloud.password, unknown.expose(), DEVICE).await;
    assert_eq!(reply.status, 409);
    assert_eq!(reply.error().error, "unknown_token");
    assert_eq!(cloud.store.list_tokens().await.unwrap(), before);
}

both_clouds!(
    wrong_password_reveals_nothing,
    wrong_password_reveals_nothing_sqlite,
    wrong_password_reveals_nothing_pg
);

async fn lockout_is_shared(cloud: TestCloud) {
    let (_, token) = device_token(&cloud, "laptop").await;
    let link = json!({"password": WRONG, "name": "laptop"}).to_string();
    for _ in 0..2 {
        assert_eq!(post(&cloud, "/v1/link", None, &link).await.status, 401);
        assert_eq!(relink(&cloud, WRONG, &token, DEVICE).await.status, 401);
    }
    assert_eq!(login_with(cloud.addr, WRONG).await.status, 401);

    let locked = relink(&cloud, &cloud.password, &token, DEVICE).await;
    assert_eq!(locked.status, 429);
    assert!(locked.header("retry-after").is_some());
    let link = json!({"password": cloud.password, "name": "laptop"}).to_string();
    assert_eq!(post(&cloud, "/v1/link", None, &link).await.status, 429);
    assert_eq!(login_with(cloud.addr, &cloud.password).await.status, 429);
}

both_clouds!(
    lockout_is_shared,
    lockout_is_shared_sqlite,
    lockout_is_shared_pg
);

async fn bad_requests_never_reach_the_password(cloud: TestCloud) {
    let (_, token) = device_token(&cloud, "laptop").await;
    let long = "x".repeat(65);
    let extra = json!({"password": WRONG, "token": token, "device_id": DEVICE, "x": 1}).to_string();
    let mut bad = vec![extra, body(WRONG, "hpd_short", DEVICE)];
    for id in ["", long.as_str(), "dev a", "dev\u{e9}", "cloud"] {
        bad.push(body(WRONG, &token, id));
    }
    for sent in &bad {
        let reply = post(&cloud, "/v1/relink", None, sent).await;
        assert_eq!(reply.status, 400, "{sent}");
    }
    let huge = body(&"p".repeat(5 * 1024), &token, DEVICE);
    assert_eq!(post(&cloud, "/v1/relink", None, &huge).await.status, 413);
    let good = body(&cloud.password, &token, DEVICE);
    let origin = Some("http://evil.test");
    assert_eq!(post(&cloud, "/v1/relink", origin, &good).await.status, 403);

    let unknown = DeviceToken::generate().unwrap();
    for _ in 0..6 {
        let reply = relink(&cloud, &cloud.password, unknown.expose(), DEVICE).await;
        assert_eq!(reply.status, 409);
    }
    relinked(&cloud, &token, &"x".repeat(64)).await;
}

both_clouds!(
    bad_requests_never_reach_the_password,
    bad_requests_never_reach_the_password_sqlite,
    bad_requests_never_reach_the_password_pg
);

/// Changes the admin password between its check and the replacement.
struct PasswordRace(Store);

#[async_trait]
impl CloudAuthStore for PasswordRace {
    async fn insert_admin_if_absent(&self, phc: &str, now: i64) -> Result<bool, StorageError> {
        self.0.insert_admin_if_absent(phc, now).await
    }
    async fn set_admin(&self, phc: &str, now: i64) -> Result<(), StorageError> {
        self.0.set_admin(phc, now).await
    }
    async fn admin_phc(&self) -> Result<Option<String>, StorageError> {
        self.0.admin_phc().await
    }
    async fn insert_token(&self, token: &NewToken) -> Result<(), StorageError> {
        self.0.insert_token(token).await
    }
    async fn active_token(&self, digest: &[u8; 32]) -> Result<Option<Uuid>, StorageError> {
        self.0.active_token(digest).await
    }
    async fn record_contact(&self, id: Uuid, contact: &Contact) -> Result<(), StorageError> {
        self.0.record_contact(id, contact).await
    }
    async fn list_tokens(&self) -> Result<Vec<TokenRow>, StorageError> {
        self.0.list_tokens().await
    }
    async fn revoke_token(&self, id: Uuid, now: i64) -> Result<RevokeOutcome, StorageError> {
        self.0.revoke_token(id, now).await
    }
    async fn replace_token(&self, r: &TokenReplacement) -> Result<ReplaceOutcome, StorageError> {
        self.0.set_admin(PHC, 9).await?;
        self.0.replace_token(r).await
    }
}

async fn password_changed_midway_is_unauthorized(store: Store) {
    let auth = AuthService::new(Arc::new(PasswordRace(store.clone()))).unwrap();
    let password = auth.ensure().await.unwrap().unwrap();
    let issued = auth.link(password.core(), "laptop").await.unwrap();
    let before = store.list_tokens().await.unwrap();
    let got = auth
        .relink(password.core(), issued.token.expose(), DEVICE)
        .await;
    assert!(matches!(
        got,
        Err(RelinkError::Link(LinkError::Unauthorized))
    ));
    assert_eq!(store.list_tokens().await.unwrap(), before);
}

both_engines!(
    password_changed_midway_is_unauthorized,
    password_changed_midway_is_unauthorized_sqlite,
    password_changed_midway_is_unauthorized_pg
);

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn logs_and_debug_never_contain_secrets() {
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish()
        .with(log_filter(tracing::Level::TRACE));
    // Global: a scoped subscriber loses events to callsite caching when tests run in parallel.
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud(dir.path()).await;
    let (old_id, token) = device_token(&cloud, "laptop").await;
    let issued = relinked(&cloud, &token, DEVICE).await;
    let unknown = DeviceToken::generate().unwrap();
    let reply = relink(&cloud, &cloud.password, unknown.expose(), DEVICE).await;
    assert_eq!(reply.status, 409);
    let reply = relink(&cloud, &cloud.password, "hpd_leakcheck", DEVICE).await;
    assert_eq!(reply.status, 400);
    let good = body(&cloud.password, &token, DEVICE);
    let origin = Some("http://evil.test");
    assert_eq!(post(&cloud, "/v1/relink", origin, &good).await.status, 403);
    for _ in 0..5 {
        assert_eq!(relink(&cloud, WRONG, &token, DEVICE).await.status, 401);
    }
    let reply = relink(&cloud, &cloud.password, &token, DEVICE).await;
    assert_eq!(reply.status, 429);

    let request = RelinkRequest {
        password: cloud.password.clone(),
        token: token.clone(),
        device_id: DEVICE.to_owned(),
    };
    let debug = format!("{request:?} {issued:?}");
    let logs = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("device relinked"), "nothing captured");
    assert!(logs.contains(&old_id.to_string()));
    assert!(logs.contains(&issued.token_id.to_string()));
    let core = cloud.password.replace('-', "");
    for secret in [
        cloud.password.as_str(),
        core.as_str(),
        &token[4..],
        &issued.token[4..],
        &unknown.expose()[4..],
        "hpd_leakcheck",
        WRONG,
    ] {
        assert!(!logs.contains(secret), "leaked in logs");
        assert!(!debug.contains(secret), "leaked in Debug");
    }
}
