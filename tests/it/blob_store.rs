use std::fs;
use std::path::Path;

use hippocampus::domain::text_hash;
use hippocampus::storage::blob::{BlobError, BlobStore, Put};
use tempfile::TempDir;

fn sha_of(bytes: &[u8]) -> String {
    text_hash(std::str::from_utf8(bytes).unwrap())
}

fn store() -> (TempDir, BlobStore) {
    let dir = TempDir::new().unwrap();
    let store = BlobStore::new(dir.path().join("blobs"));
    (dir, store)
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

#[test]
fn put_new_writes_bytes_with_private_modes() {
    let (_dir, store) = store();
    let bytes = b"invented png bytes";
    let sha = sha_of(bytes);
    assert_eq!(store.put(&sha, bytes).unwrap(), Put::Written);
    let path = store.path(&sha).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(names(store.root()), [sha.as_str()]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(store.root()), 0o700);
    }
    store.sync().unwrap();
}

#[cfg(unix)]
#[test]
fn existing_directory_is_tightened_to_0700() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, store) = store();
    fs::create_dir(store.root()).unwrap();
    fs::set_permissions(store.root(), fs::Permissions::from_mode(0o755)).unwrap();
    let bytes = b"invented bytes";
    store.put(&sha_of(bytes), bytes).unwrap();
    let mode = fs::metadata(store.root()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
}

#[test]
fn same_bytes_are_stored_once() {
    let (_dir, store) = store();
    let bytes = b"invented jpeg bytes";
    let sha = sha_of(bytes);
    assert_eq!(store.put(&sha, bytes).unwrap(), Put::Written);
    let before = fs::metadata(store.path(&sha).unwrap())
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(store.put(&sha, bytes).unwrap(), Put::Existing);
    let after = fs::metadata(store.path(&sha).unwrap())
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(before, after);
    assert_eq!(names(store.root()).len(), 1);
}

#[test]
fn wrong_hash_touches_nothing() {
    let (_dir, store) = store();
    let err = store.put(&sha_of(b"other bytes"), b"invented bytes");
    assert!(matches!(err, Err(BlobError::HashMismatch)));
    assert!(!store.root().exists());
}

#[test]
fn corrupt_existing_file_is_healed() {
    let (_dir, store) = store();
    let bytes = b"invented gif bytes";
    let sha = sha_of(bytes);
    store.put(&sha, bytes).unwrap();
    let path = store.path(&sha).unwrap();
    fs::write(&path, b"garbage").unwrap();
    assert_eq!(store.put(&sha, bytes).unwrap(), Put::Written);
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn stale_tmp_file_is_replaced() {
    let (_dir, store) = store();
    let bytes = b"invented webp bytes";
    let sha = sha_of(bytes);
    fs::create_dir(store.root()).unwrap();
    fs::write(store.root().join(format!("{sha}.tmp")), b"partial").unwrap();
    assert_eq!(store.put(&sha, bytes).unwrap(), Put::Written);
    assert_eq!(names(store.root()), [sha]);
}

#[test]
fn bad_names_are_rejected() {
    let (_dir, store) = store();
    assert!(matches!(store.path("../x"), Err(BlobError::BadHash)));
    assert!(matches!(
        store.path(&"A".repeat(64)),
        Err(BlobError::BadHash)
    ));
    assert!(matches!(
        store.put("../x", b"invented bytes"),
        Err(BlobError::BadHash)
    ));
}

#[test]
fn beside_derives_blobs_dir_from_db_path() {
    assert_eq!(
        BlobStore::beside(Path::new("dir/h.db")).root(),
        Path::new("dir/blobs")
    );
    assert_eq!(
        BlobStore::beside(Path::new("h.db")).root(),
        Path::new("blobs")
    );
}

#[test]
fn list_skips_tmp_and_non_hex() {
    let (_dir, store) = store();
    assert!(store.list().unwrap().is_empty());
    let (a, b) = (b"invented a", b"invented b");
    store.put(&sha_of(a), a).unwrap();
    store.put(&sha_of(b), b).unwrap();
    fs::write(store.root().join(format!("{}.tmp", sha_of(a))), b"x").unwrap();
    fs::write(store.root().join("notes.txt"), b"x").unwrap();
    fs::write(store.root().join("A".repeat(64)), b"x").unwrap();
    let mut want = vec![sha_of(a), sha_of(b)];
    want.sort();
    assert_eq!(store.list().unwrap(), want);
}

#[test]
fn remove_missing_is_ok() {
    let (_dir, store) = store();
    let bytes = b"invented bytes";
    let sha = sha_of(bytes);
    store.remove(&sha).unwrap();
    store.put(&sha, bytes).unwrap();
    store.remove(&sha).unwrap();
    assert!(!store.has(&sha).unwrap());
    store.remove(&sha).unwrap();
    assert!(matches!(store.remove("zz"), Err(BlobError::BadHash)));
}
