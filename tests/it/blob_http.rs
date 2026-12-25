use crate::common;
use crate::replica;

use common::both_clouds;
use common::{RawReply, TestCloud, device_token, http, http_bytes};
use hippocampus::domain::change::{BlobCreate, MarkerSet, PAYLOAD_V};
use hippocampus::domain::{Change, blob_id, marker_id};
use hippocampus::schemas::{
    BlobsMissingRequest, BlobsMissingResponse, MAX_BLOB_BYTES, MarkerResponse, PullResponse,
    PushRequest, WIRE_V,
};
use hippocampus::sync::wire;
use replica::rec;
use sha2::{Digest, Sha256};

const DEVICE: &str = "dev-a";

fn sha(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn laptop_token(cloud: &TestCloud) -> String {
    device_token(cloud, "laptop").await.1
}

async fn push(cloud: &TestCloud, token: &str, n: u128, change: Change) {
    let change = wire::encode(&rec(n, DEVICE, 1_000 + n as u64, 0, change)).unwrap();
    let body = serde_json::to_string(&PushRequest {
        v: WIRE_V,
        changes: vec![change],
    })
    .unwrap();
    let reply = http(cloud.addr, "/v1/changes", Some(token), None, Some(body)).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
}

async fn register_blob(cloud: &TestCloud, token: &str, n: u128, sha256: &str, size: i64) {
    let blob = BlobCreate {
        v: PAYLOAD_V,
        sha256: sha256.to_owned(),
        mime: "image/png".to_owned(),
        size,
        created_at: 1,
    };
    push(cloud, token, n, Change::BlobCreate(blob_id(sha256), blob)).await;
}

async fn call(cloud: &TestCloud, method: &str, path: &str, token: &str, body: &[u8]) -> RawReply {
    let body = (!body.is_empty()).then(|| body.to_vec());
    http_bytes(cloud.addr, method, path, Some(token), None, body).await
}

async fn put(cloud: &TestCloud, token: &str, sha256: &str, body: &[u8]) -> RawReply {
    call(cloud, "PUT", &format!("/v1/blobs/{sha256}"), token, body).await
}

async fn get(cloud: &TestCloud, token: &str, sha256: &str) -> RawReply {
    call(cloud, "GET", &format!("/v1/blobs/{sha256}"), token, &[]).await
}

async fn missing(cloud: &TestCloud, token: &str, hashes: Vec<String>) -> RawReply {
    let body = serde_json::to_vec(&BlobsMissingRequest {
        v: WIRE_V,
        sha256: hashes,
    })
    .unwrap();
    call(cloud, "POST", "/v1/blobs/missing", token, &body).await
}

fn blob_file(cloud: &TestCloud, sha256: &str) -> std::path::PathBuf {
    cloud.dir.join("blobs").join(sha256)
}

async fn put_then_get_round_trip(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let bytes = b"invented attachment bytes".to_vec();
    let digest = sha(&bytes);
    register_blob(&cloud, &token, 1, &digest, bytes.len() as i64).await;
    assert_eq!(put(&cloud, &token, &digest, &bytes).await.status, 204);
    let reply = get(&cloud, &token, &digest).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, bytes);
    assert_eq!(std::fs::read(blob_file(&cloud, &digest)).unwrap(), bytes);
}

async fn put_without_metadata_409(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let bytes = b"orphan".to_vec();
    let digest = sha(&bytes);
    assert_eq!(put(&cloud, &token, &digest, &bytes).await.status, 409);
    assert!(!blob_file(&cloud, &digest).exists());
}

async fn put_wrong_size_422(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let bytes = b"sized blob".to_vec();
    let digest = sha(&bytes);
    register_blob(&cloud, &token, 1, &digest, bytes.len() as i64 + 1).await;
    assert_eq!(put(&cloud, &token, &digest, &bytes).await.status, 422);
    assert!(!blob_file(&cloud, &digest).exists());
}

async fn put_wrong_hash_422(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let digest = sha(b"claimed content");
    register_blob(&cloud, &token, 1, &digest, 15).await;
    let reply = put(&cloud, &token, &digest, b"other content!!").await;
    assert_eq!(reply.status, 422);
    assert!(!blob_file(&cloud, &digest).exists());
}

async fn put_existing_204(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let bytes = b"twice".to_vec();
    let digest = sha(&bytes);
    register_blob(&cloud, &token, 1, &digest, bytes.len() as i64).await;
    assert_eq!(put(&cloud, &token, &digest, &bytes).await.status, 204);
    assert_eq!(put(&cloud, &token, &digest, &bytes).await.status, 204);
}

async fn put_over_limit_413(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let bytes = vec![7u8; MAX_BLOB_BYTES + 1];
    let digest = sha(&bytes);
    register_blob(&cloud, &token, 1, &digest, bytes.len() as i64).await;
    assert_eq!(put(&cloud, &token, &digest, &bytes).await.status, 413);
    assert!(!blob_file(&cloud, &digest).exists());
}

async fn get_missing_404(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    assert_eq!(get(&cloud, &token, &sha(b"absent")).await.status, 404);
}

async fn bad_hash_400(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    for bad in ["zz", "..%2Fx", "..", &"A".repeat(64), &"a".repeat(63)] {
        assert_eq!(get(&cloud, &token, bad).await.status, 400, "get {bad}");
        assert_eq!(
            put(&cloud, &token, bad, b"x").await.status,
            400,
            "put {bad}"
        );
    }
    let reply = missing(&cloud, &token, vec!["../x".to_owned()]).await;
    assert_eq!(reply.status, 400);
}

async fn missing_reports_subset(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let (a, b, c) = (b"one".to_vec(), b"two".to_vec(), b"three".to_vec());
    let (ha, hb, hc) = (sha(&a), sha(&b), sha(&c));
    register_blob(&cloud, &token, 1, &hb, b.len() as i64).await;
    assert_eq!(put(&cloud, &token, &hb, &b).await.status, 204);
    let reply = missing(&cloud, &token, vec![hc.clone(), hb, ha.clone()]).await;
    assert_eq!(reply.status, 200);
    let parsed: BlobsMissingResponse = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(parsed.v, WIRE_V);
    assert_eq!(parsed.missing, vec![hc, ha]);
}

async fn missing_too_many_400(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let hashes = (0..1001)
        .map(|n| sha(&n.to_string().into_bytes()))
        .collect();
    assert_eq!(missing(&cloud, &token, hashes).await.status, 400);
    let body = br#"{"v":2,"sha256":[]}"#;
    assert_eq!(
        call(&cloud, "POST", "/v1/blobs/missing", &token, body)
            .await
            .status,
        422
    );
}

async fn marker_absent_then_present(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let present = |reply: RawReply| {
        assert_eq!(reply.status, 200);
        serde_json::from_slice::<MarkerResponse>(&reply.body)
            .unwrap()
            .present
    };
    let path = "/v1/markers/migrated:v1";
    assert!(!present(call(&cloud, "GET", path, &token, &[]).await));
    let marker = MarkerSet {
        v: PAYLOAD_V,
        name: "migrated:v1".to_owned(),
        source_sha256: sha(b"source"),
    };
    push(
        &cloud,
        &token,
        1,
        Change::MarkerSet(marker_id("migrated:v1"), marker),
    )
    .await;
    assert!(present(call(&cloud, "GET", path, &token, &[]).await));
    for bad in ["Upper", "a_b", &"a".repeat(65)] {
        let reply = call(&cloud, "GET", &format!("/v1/markers/{bad}"), &token, &[]).await;
        assert_eq!(reply.status, 400, "{bad}");
    }
}

fn blob_requests(digest: &str) -> Vec<(&'static str, String, Vec<u8>)> {
    let missing = serde_json::to_vec(&BlobsMissingRequest {
        v: WIRE_V,
        sha256: vec![digest.to_owned()],
    })
    .unwrap();
    vec![
        ("GET", format!("/v1/blobs/{digest}"), vec![]),
        ("PUT", format!("/v1/blobs/{digest}"), b"x".to_vec()),
        ("POST", "/v1/blobs/missing".to_owned(), missing),
        ("GET", "/v1/markers/some-name".to_owned(), vec![]),
    ]
}

async fn blob_routes_need_device_token(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let digest = sha(b"auth");
    let (token_id, revoked) = device_token(&cloud, "old").await;
    cloud.auth.revoke(token_id).await.unwrap();
    for (method, path, body) in blob_requests(&digest) {
        let body = (!body.is_empty()).then_some(body);
        for credential in [None, Some(revoked.as_str())] {
            let reply = http_bytes(cloud.addr, method, &path, credential, None, body.clone()).await;
            assert_eq!(reply.status, 401, "{method} {path} {credential:?}");
        }
    }
    assert_eq!(get(&cloud, &token, &digest).await.status, 404);
}

async fn blob_routes_reject_origin_403(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    for (method, path, body) in blob_requests(&sha(b"origin")) {
        let body = (!body.is_empty()).then_some(body);
        let origin = Some("http://evil.example");
        let reply = http_bytes(cloud.addr, method, &path, Some(&token), origin, body).await;
        assert_eq!(reply.status, 403, "{method} {path}");
    }
}

async fn pull_reports_head(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let digest = sha(b"head");
    register_blob(&cloud, &token, 1, &digest, 4).await;
    register_blob(&cloud, &token, 2, &sha(b"head2"), 5).await;
    let reply = call(&cloud, "GET", "/v1/changes?after=0", &token, &[]).await;
    assert_eq!(reply.status, 200);
    let pulled: PullResponse = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(pulled.changes.len(), 2);
    assert_eq!(pulled.head, pulled.next_cursor);
    assert!(pulled.head >= 2);
    let reply = call(&cloud, "GET", "/v1/changes?after=999", &token, &[]).await;
    let beyond: PullResponse = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(beyond.head, pulled.head);
    assert_eq!(beyond.next_cursor, 999);
}

both_clouds!(
    put_then_get_round_trip,
    put_then_get_round_trip_sqlite,
    put_then_get_round_trip_pg
);
both_clouds!(
    put_without_metadata_409,
    put_without_metadata_409_sqlite,
    put_without_metadata_409_pg
);
both_clouds!(
    put_wrong_size_422,
    put_wrong_size_422_sqlite,
    put_wrong_size_422_pg
);
both_clouds!(
    put_wrong_hash_422,
    put_wrong_hash_422_sqlite,
    put_wrong_hash_422_pg
);
both_clouds!(
    put_existing_204,
    put_existing_204_sqlite,
    put_existing_204_pg
);
both_clouds!(
    put_over_limit_413,
    put_over_limit_413_sqlite,
    put_over_limit_413_pg
);
both_clouds!(get_missing_404, get_missing_404_sqlite, get_missing_404_pg);
both_clouds!(bad_hash_400, bad_hash_400_sqlite, bad_hash_400_pg);
both_clouds!(
    missing_reports_subset,
    missing_reports_subset_sqlite,
    missing_reports_subset_pg
);
both_clouds!(
    missing_too_many_400,
    missing_too_many_400_sqlite,
    missing_too_many_400_pg
);
both_clouds!(
    marker_absent_then_present,
    marker_absent_then_present_sqlite,
    marker_absent_then_present_pg
);
both_clouds!(
    blob_routes_need_device_token,
    blob_routes_need_device_token_sqlite,
    blob_routes_need_device_token_pg
);
both_clouds!(
    blob_routes_reject_origin_403,
    blob_routes_reject_origin_403_sqlite,
    blob_routes_reject_origin_403_pg
);
both_clouds!(
    pull_reports_head,
    pull_reports_head_sqlite,
    pull_reports_head_pg
);
