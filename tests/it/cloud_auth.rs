use hippocampus::domain::change::{NodeCreate, PAYLOAD_V};
use std::sync::Arc;

use hippocampus::domain::{AdminPassword, Change, ChangeRecord, DeviceToken, Hlc, NodeType};
use hippocampus::services::{AuthError, AuthService, LinkError};
use hippocampus::storage::sqlite::{Role, SqliteStorage, changes_is_empty};
use hippocampus::storage::{CloudAuthStore, NewToken, RevokeOutcome, Storage, StorageError};
use tempfile::TempDir;
use uuid::Uuid;

const PHC_A: &str = "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNo";
const PHC_B: &str = "$argon2id$v=19$m=19456,t=2,p=1$b3RoZXI$b3RoZXJoYXNo";

async fn cloud(dir: &TempDir) -> SqliteStorage {
    SqliteStorage::open_with(&dir.path().join("h.db"), Role::Cloud)
        .await
        .unwrap()
}

fn new_token(name: &str) -> (DeviceToken, NewToken) {
    let t = DeviceToken::generate().unwrap();
    let row = NewToken {
        token_id: Uuid::now_v7(),
        digest: t.digest(),
        name: name.to_owned(),
        created_at: 1_000,
    };
    (t, row)
}

#[tokio::test]
async fn storage_admin_singleton() {
    let dir = TempDir::new().unwrap();
    let s = cloud(&dir).await;
    assert_eq!(s.admin_phc().await.unwrap(), None);
    assert!(s.insert_admin_if_absent(PHC_A, 1).await.unwrap());
    assert!(!s.insert_admin_if_absent(PHC_B, 2).await.unwrap());
    assert_eq!(s.admin_phc().await.unwrap().as_deref(), Some(PHC_A));
    s.set_admin(PHC_B, 3).await.unwrap();
    assert_eq!(s.admin_phc().await.unwrap().as_deref(), Some(PHC_B));
}

#[tokio::test]
async fn storage_active_token_and_revoke() {
    let dir = TempDir::new().unwrap();
    let s = cloud(&dir).await;
    let (_, row) = new_token("laptop");
    s.insert_token(&row).await.unwrap();
    assert!(s.active_token(&row.digest).await.unwrap().is_some());
    assert!(s.active_token(&[0u8; 32]).await.unwrap().is_none());

    assert_eq!(
        s.revoke_token(Uuid::now_v7(), 5).await.unwrap(),
        RevokeOutcome::NotFound
    );
    assert_eq!(
        s.revoke_token(row.token_id, 5).await.unwrap(),
        RevokeOutcome::Revoked
    );
    assert!(s.active_token(&row.digest).await.unwrap().is_none());
    assert_eq!(
        s.revoke_token(row.token_id, 6).await.unwrap(),
        RevokeOutcome::AlreadyRevoked
    );

    let listed = s.list_tokens().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].token_id, row.token_id);
    assert_eq!(listed[0].name, "laptop");
    assert_eq!(listed[0].revoked_at, Some(5));
}

#[tokio::test]
async fn storage_role_mismatch() {
    let device_dir = TempDir::new().unwrap();
    let device_db = device_dir.path().join("h.db");
    drop(SqliteStorage::open(&device_db).await.unwrap());
    assert!(matches!(
        SqliteStorage::open_with(&device_db, Role::Cloud).await,
        Err(StorageError::RoleMismatch { .. })
    ));

    let cloud_dir = TempDir::new().unwrap();
    let cloud_db = cloud_dir.path().join("h.db");
    let s = SqliteStorage::open_with(&cloud_db, Role::Cloud)
        .await
        .unwrap();
    assert_eq!(s.device_id(), "cloud");
    drop(s);
    assert!(matches!(
        SqliteStorage::open(&cloud_db).await,
        Err(StorageError::RoleMismatch { .. })
    ));
    let again = SqliteStorage::open_with(&cloud_db, Role::Cloud)
        .await
        .unwrap();
    assert_eq!(again.device_id(), "cloud");
}

#[tokio::test]
async fn storage_changes_is_empty() {
    let dir = TempDir::new().unwrap();
    let db = dir.path().join("h.db");
    assert!(changes_is_empty(&db).await.unwrap());

    let s = SqliteStorage::open(&db).await.unwrap();
    assert!(changes_is_empty(&db).await.unwrap());

    let record = ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: "dev-a".to_owned(),
        hlc: Hlc { ms: 10, counter: 0 },
        change: Change::NodeCreate(
            Uuid::from_u128(1),
            NodeCreate {
                v: PAYLOAD_V,
                node_type: NodeType::Person,
                name: "Invented Person".into(),
                summary: None,
                created_at: 1,
            },
        ),
    };
    let mut tx = s.begin_write().await.unwrap();
    assert!(tx.append_applied(&record, false).await.unwrap());
    tx.commit().await.unwrap();
    assert!(!changes_is_empty(&db).await.unwrap());
}

async fn service(dir: &TempDir) -> (Arc<SqliteStorage>, AuthService) {
    let store = Arc::new(cloud(dir).await);
    let svc = AuthService::new(store.clone()).unwrap();
    (store, svc)
}

fn db_bytes_contain(dir: &TempDir, needle: &str) -> bool {
    ["h.db", "h.db-wal"].iter().any(|f| {
        std::fs::read(dir.path().join(f))
            .map(|b| b.windows(needle.len()).any(|w| w == needle.as_bytes()))
            .unwrap_or(false)
    })
}

#[tokio::test]
async fn service_ensure_once() {
    let dir = TempDir::new().unwrap();
    let (store, svc) = service(&dir).await;
    let pw = svc.ensure().await.unwrap().expect("first ensure inserts");
    let phc = store.admin_phc().await.unwrap().unwrap();
    assert!(phc.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
    assert!(!phc.contains(pw.core()));
    assert!(!db_bytes_contain(&dir, pw.core()));
    assert!(svc.ensure().await.unwrap().is_none());
    assert_eq!(store.admin_phc().await.unwrap().unwrap(), phc);
}

#[tokio::test]
async fn service_reset_rotates() {
    let dir = TempDir::new().unwrap();
    let (store, svc) = service(&dir).await;
    let old = svc.ensure().await.unwrap().unwrap();
    let issued = svc.link(old.core(), "laptop").await.unwrap();
    let new = svc.reset().await.unwrap();
    assert_ne!(old, new);
    assert!(matches!(
        svc.link(old.core(), "phone").await,
        Err(LinkError::Unauthorized)
    ));
    svc.link(&new.grouped(), "phone").await.unwrap();
    assert!(
        store
            .active_token(&issued.token.digest())
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn adopt_sets_then_noops_then_rotates() {
    let dir = TempDir::new().unwrap();
    let (_, svc) = service(&dir).await;
    let first = AdminPassword::parse("first-password-0123456789").unwrap();
    let second = AdminPassword::parse("second-password-987654321").unwrap();
    assert!(svc.adopt(&first).await.unwrap());
    svc.link(first.core(), "a").await.unwrap();
    assert!(!svc.adopt(&first).await.unwrap());
    assert!(svc.adopt(&second).await.unwrap());
    assert!(matches!(
        svc.link(first.core(), "b").await,
        Err(LinkError::Unauthorized)
    ));
    svc.link(second.core(), "b").await.unwrap();
    assert!(!svc.adopt(&second).await.unwrap());
}

#[tokio::test]
async fn service_link_issues_hashed_token() {
    let dir = TempDir::new().unwrap();
    let (store, svc) = service(&dir).await;
    let pw = svc.ensure().await.unwrap().unwrap();
    let issued = svc.link(pw.core(), "laptop").await.unwrap();
    let token = issued.token.expose().to_owned();
    assert_eq!(issued.token.digest(), DeviceToken::digest_of(&token));
    assert!(
        store
            .active_token(&issued.token.digest())
            .await
            .unwrap()
            .is_some()
    );
    let listed = svc.list().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].token_id, issued.token_id);
    assert_eq!(listed[0].name, "laptop");
    assert!(!db_bytes_contain(&dir, &token));
}

#[tokio::test]
async fn service_link_wrong_password() {
    let dir = TempDir::new().unwrap();
    let (_, svc) = service(&dir).await;
    svc.ensure().await.unwrap().unwrap();
    let other = hippocampus::domain::AdminPassword::generate().unwrap();
    assert!(matches!(
        svc.link(other.core(), "laptop").await,
        Err(LinkError::Unauthorized)
    ));
    assert!(svc.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn service_link_accepts_dashless_password() {
    let dir = TempDir::new().unwrap();
    let (_, svc) = service(&dir).await;
    let pw = svc.ensure().await.unwrap().unwrap();
    svc.link(&pw.grouped(), "a").await.unwrap();
    svc.link(&format!(" {} \n", pw.core()), "b").await.unwrap();
    assert_eq!(svc.list().await.unwrap().len(), 2);
}

#[tokio::test]
async fn service_link_validates_input() {
    let dir = TempDir::new().unwrap();
    let (_, svc) = service(&dir).await;
    let pw = svc.ensure().await.unwrap().unwrap();
    for name in ["", &"x".repeat(65), "bad\nname"] {
        assert!(matches!(
            svc.link(pw.core(), name).await,
            Err(LinkError::Invalid)
        ));
    }
    assert!(matches!(
        svc.link(&"p".repeat(257), "ok").await,
        Err(LinkError::Invalid)
    ));
}

#[tokio::test]
async fn service_link_locks_after_five_failures() {
    let dir = TempDir::new().unwrap();
    let (_, svc) = service(&dir).await;
    let pw = svc.ensure().await.unwrap().unwrap();
    for _ in 0..5 {
        assert!(matches!(
            svc.link("wrong", "laptop").await,
            Err(LinkError::Unauthorized)
        ));
    }
    assert!(matches!(
        svc.link(pw.core(), "laptop").await,
        Err(LinkError::Locked { .. })
    ));
}

#[tokio::test]
async fn service_revoke_outcomes() {
    let dir = TempDir::new().unwrap();
    let (store, svc) = service(&dir).await;
    let pw = svc.ensure().await.unwrap().unwrap();
    let issued = svc.link(pw.core(), "laptop").await.unwrap();
    svc.revoke(issued.token_id).await.unwrap();
    assert!(
        store
            .active_token(&issued.token.digest())
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        svc.revoke(issued.token_id).await,
        Err(AuthError::AlreadyRevoked)
    ));
    assert!(matches!(
        svc.revoke(Uuid::now_v7()).await,
        Err(AuthError::NotFound)
    ));
}

#[tokio::test]
async fn verify_admin_ok_wrong_invalid() {
    let dir = TempDir::new().unwrap();
    let (_, svc) = service(&dir).await;
    let pw = svc.ensure().await.unwrap().unwrap();
    svc.verify_admin(pw.core()).await.unwrap();
    svc.verify_admin(&pw.grouped()).await.unwrap();
    assert!(matches!(
        svc.verify_admin("wrong").await,
        Err(LinkError::Unauthorized)
    ));
    for _ in 0..10 {
        assert!(matches!(
            svc.verify_admin(&"p".repeat(257)).await,
            Err(LinkError::Invalid)
        ));
    }
    svc.verify_admin(pw.core()).await.unwrap();
}

#[tokio::test]
async fn link_and_verify_share_lockout() {
    let dir = TempDir::new().unwrap();
    let (_, svc) = service(&dir).await;
    let pw = svc.ensure().await.unwrap().unwrap();
    for _ in 0..3 {
        assert!(matches!(
            svc.link("wrong", "laptop").await,
            Err(LinkError::Unauthorized)
        ));
    }
    for _ in 0..2 {
        assert!(matches!(
            svc.verify_admin("wrong").await,
            Err(LinkError::Unauthorized)
        ));
    }
    assert!(matches!(
        svc.verify_admin(pw.core()).await,
        Err(LinkError::Locked { .. })
    ));
}

#[tokio::test]
async fn store_accessor_same_store() {
    let dir = TempDir::new().unwrap();
    let (store, svc) = service(&dir).await;
    assert_eq!(svc.store().admin_phc().await.unwrap(), None);
    svc.ensure().await.unwrap().unwrap();
    assert_eq!(
        svc.store().admin_phc().await.unwrap(),
        store.admin_phc().await.unwrap()
    );
    assert!(svc.store().admin_phc().await.unwrap().is_some());
}
