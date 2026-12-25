use crate::replica;

use hippocampus::domain::change::{BlobCreate, MarkerSet};
use hippocampus::domain::{Change, blob_id, marker_id, text_hash};
use hippocampus::schemas::{BlobsMissingRequest, PullResponse};
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use hippocampus::storage::sqlite::SqliteStorage;
use replica::{Replica, dump_path, rec};
use tempfile::TempDir;

fn marker(n: u128, name: &str) -> hippocampus::domain::ChangeRecord {
    let change = Change::MarkerSet(
        marker_id(name),
        MarkerSet {
            v: 1,
            name: name.to_owned(),
            source_sha256: text_hash("invented source"),
        },
    );
    rec(n, "dev-a", 1_700_000_000_000 + n as u64, 0, change)
}

fn blob(n: u128, text: &str, size: i64) -> (String, hippocampus::domain::ChangeRecord) {
    let sha = text_hash(text);
    let change = Change::BlobCreate(
        blob_id(&sha),
        BlobCreate {
            v: 1,
            sha256: sha.clone(),
            mime: "image/png".to_owned(),
            size,
            created_at: 1_700_000_000_000,
        },
    );
    (
        sha,
        rec(n, "dev-a", 1_700_000_000_000 + n as u64, 0, change),
    )
}

#[tokio::test]
async fn changes_head_zero_then_max() {
    let r = Replica::open().await;
    assert_eq!(r.storage.changes_head().await.unwrap(), 0);
    r.apply(&[marker(1, "m:one"), marker(2, "m:two")])
        .await
        .unwrap();
    let max = r.log_after(0).await.last().unwrap().seq;
    assert_eq!(r.storage.changes_head().await.unwrap(), max);
    assert!(max >= 2);
}

#[tokio::test]
async fn has_change_finds_marker() {
    let r = Replica::open().await;
    assert!(!r.storage.has_change(marker_id("m:one")).await.unwrap());
    r.apply(&[marker(1, "m:one")]).await.unwrap();
    assert!(r.storage.has_change(marker_id("m:one")).await.unwrap());
    assert!(!r.storage.has_change(marker_id("m:other")).await.unwrap());
}

#[tokio::test]
async fn blob_hashes_lists_metadata() {
    let r = Replica::open().await;
    assert!(r.storage.blob_hashes().await.unwrap().is_empty());
    let (sha_a, a) = blob(1, "invented bytes a", 17);
    let (sha_b, b) = blob(2, "invented bytes b", 3);
    r.apply(&[a, b]).await.unwrap();
    let mut want = vec![(sha_a, 17), (sha_b, 3)];
    want.sort();
    assert_eq!(r.storage.blob_hashes().await.unwrap(), want);
}

#[tokio::test]
async fn blob_size_some_none() {
    let r = Replica::open().await;
    let (sha, a) = blob(1, "invented bytes a", 17);
    r.apply(&[a]).await.unwrap();
    assert_eq!(r.storage.blob_size(&sha).await.unwrap(), Some(17));
    let other = text_hash("never stored");
    assert_eq!(r.storage.blob_size(&other).await.unwrap(), None);
}

#[tokio::test]
async fn backup_to_is_complete_and_0600() {
    let r = Replica::open().await;
    r.remember(serde_json::json!({
        "entities": [{"type": "Person", "name": "Invented Person", "aliases": []}]
    }))
    .await;
    let (_, a) = blob(1, "invented bytes a", 17);
    r.apply(&[a, marker(2, "m:one")]).await.unwrap();

    let dir = TempDir::new().unwrap();
    let dst = dir.path().join("backups").join("copy.db");
    std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
    r.storage.backup_to(&dst).await.unwrap();

    assert_eq!(dump_path(&dst).await, r.dump().await);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    let copy = SqliteStorage::open(&dst).await.unwrap();
    assert_eq!(
        copy.changes_head().await.unwrap(),
        r.storage.changes_head().await.unwrap()
    );
}

#[test]
fn blob_store_has() {
    let dir = TempDir::new().unwrap();
    let store = BlobStore::new(dir.path().join("blobs"));
    let bytes = b"invented png bytes";
    let sha = text_hash(std::str::from_utf8(bytes).unwrap());
    assert!(!store.has(&sha).unwrap());
    store.put(&sha, bytes).unwrap();
    assert!(store.has(&sha).unwrap());
    assert!(store.has("../x").is_err());
}

#[test]
fn pull_response_head_defaults_to_zero() {
    let old = r#"{"v":1,"changes":[],"next_cursor":3,"has_more":false}"#;
    let parsed: PullResponse = serde_json::from_str(old).unwrap();
    assert_eq!(parsed.head, 0);
}

#[test]
fn blobs_missing_request_denies_unknown_fields() {
    let ok = r#"{"v":1,"sha256":[]}"#;
    assert!(serde_json::from_str::<BlobsMissingRequest>(ok).is_ok());
    let bad = r#"{"v":1,"sha256":[],"extra":1}"#;
    assert!(serde_json::from_str::<BlobsMissingRequest>(bad).is_err());
}
