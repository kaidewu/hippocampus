use crate::common;
use crate::replica;

use common::both_clouds;
use common::{Http, TestCloud, device_token, http};
use hippocampus::domain::change::{NodeCreate, NodeFields, NodeSet, PAYLOAD_V};
use hippocampus::domain::{Change, NodeType};
use hippocampus::schemas::{
    ErrorBody, PullResponse, PushRequest, PushResponse, WIRE_V, WireChange,
};
use hippocampus::sync::wire;
use replica::rec;
use uuid::Uuid;

const DEVICE: &str = "dev-a";

fn uid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn node(n: u128, device: &str, name: &str) -> WireChange {
    let payload = NodeCreate {
        v: PAYLOAD_V,
        node_type: NodeType::Person,
        name: name.to_owned(),
        summary: None,
        created_at: 1,
    };
    let change = Change::NodeCreate(uid(1_000 + n), payload);
    wire::encode(&rec(n, device, 1_000 + n as u64, 0, change)).unwrap()
}

fn summary(n: u128, node_n: u128, device: &str, text: &str) -> WireChange {
    let payload = NodeSet {
        v: PAYLOAD_V,
        set: NodeFields {
            name: None,
            summary: Some(text.to_owned()),
            status: None,
        },
    };
    let change = Change::NodeUpdate(uid(1_000 + node_n), payload);
    wire::encode(&rec(n, device, 1_000 + n as u64, 0, change)).unwrap()
}

fn push_body(changes: Vec<WireChange>) -> String {
    serde_json::to_string(&PushRequest { v: WIRE_V, changes }).unwrap()
}

async fn push(cloud: &TestCloud, token: &str, changes: Vec<WireChange>) -> Http {
    http(
        cloud.addr,
        "/v1/changes",
        Some(token),
        None,
        Some(push_body(changes)),
    )
    .await
}

async fn pull(cloud: &TestCloud, token: &str, after: i64) -> Http {
    let path = format!("/v1/changes?after={after}");
    http(cloud.addr, &path, Some(token), None, None).await
}

fn error_of(reply: &Http) -> String {
    serde_json::from_str::<ErrorBody>(&reply.body)
        .unwrap()
        .error
}

fn pushed(reply: &Http) -> PushResponse {
    assert_eq!(reply.status, 200, "{}", reply.body);
    serde_json::from_str(&reply.body).unwrap()
}

fn pulled(reply: &Http) -> PullResponse {
    assert_eq!(reply.status, 200, "{}", reply.body);
    serde_json::from_str(&reply.body).unwrap()
}

async fn stored(cloud: &TestCloud) -> usize {
    cloud.storage.changes_after(0, 100_000).await.unwrap().len()
}

async fn laptop_token(cloud: &TestCloud) -> String {
    device_token(cloud, "laptop").await.1
}

fn basic() -> Vec<WireChange> {
    vec![
        node(1, DEVICE, "Ona Reed"),
        node(2, DEVICE, "Teo Brandt"),
        summary(3, 1, DEVICE, "Runs the book club."),
    ]
}

async fn push_then_pull_round_trip(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let sent = basic();
    let reply = pushed(&push(&cloud, &token, sent.clone()).await);
    assert_eq!((reply.v, reply.applied, reply.duplicates), (WIRE_V, 3, 0));

    let page = pulled(&pull(&cloud, &token, 0).await);
    assert_eq!(page.v, WIRE_V);
    assert_eq!(page.changes, sent);
    assert!(!page.has_more);
    let last = cloud.storage.changes_after(0, 100).await.unwrap();
    assert_eq!(page.next_cursor, last.last().unwrap().seq);

    let empty = pulled(&pull(&cloud, &token, page.next_cursor).await);
    assert!(empty.changes.is_empty() && !empty.has_more);
    assert_eq!(empty.next_cursor, page.next_cursor);
}

async fn push_is_idempotent(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    push(&cloud, &token, basic()).await;
    let again = pushed(&push(&cloud, &token, basic()).await);
    assert_eq!((again.applied, again.duplicates), (0, 3));
    assert_eq!(stored(&cloud).await, 3);
    let none = pushed(&push(&cloud, &token, Vec::new()).await);
    assert_eq!((none.applied, none.duplicates), (0, 0));
}

async fn push_rejects_whole_batch(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let mut bad_hlc = node(2, DEVICE, "Teo Brandt");
    bad_hlc.hlc = "nope".to_owned();
    let reply = push(&cloud, &token, vec![node(1, DEVICE, "Ona Reed"), bad_hlc]).await;
    assert_eq!((reply.status, error_of(&reply).as_str()), (422, "invalid"));
    assert_eq!(stored(&cloud).await, 0);

    let empty_name = node(3, DEVICE, "   ");
    let reply = push(
        &cloud,
        &token,
        vec![node(1, DEVICE, "Ona Reed"), empty_name],
    )
    .await;
    assert_eq!((reply.status, error_of(&reply).as_str()), (422, "invalid"));
    assert_eq!(stored(&cloud).await, 0);
}

async fn push_cloud_device_id_422(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let reply = push(&cloud, &token, vec![node(1, "cloud", "Ona Reed")]).await;
    assert_eq!((reply.status, error_of(&reply).as_str()), (422, "invalid"));
    assert_eq!(stored(&cloud).await, 0);
}

async fn push_mixed_device_ids_422(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let mixed = vec![node(1, "dev-a", "Ona Reed"), node(2, "dev-b", "Teo Brandt")];
    let reply = push(&cloud, &token, mixed).await;
    assert_eq!((reply.status, error_of(&reply).as_str()), (422, "invalid"));
    assert_eq!(stored(&cloud).await, 0);
}

async fn push_missing_dependency_409(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let orphan = summary(2, 9, DEVICE, "ghost");
    let reply = push(&cloud, &token, vec![node(1, DEVICE, "Ona Reed"), orphan]).await;
    assert_eq!(reply.status, 409);
    assert_eq!(error_of(&reply), "missing_dependency");
    assert_eq!(stored(&cloud).await, 0);
}

async fn push_unsupported_422(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let mut future = node(1, DEVICE, "Ona Reed");
    future.op = "rename".to_owned();
    let reply = push(&cloud, &token, vec![future]).await;
    assert_eq!(
        (reply.status, error_of(&reply).as_str()),
        (422, "unsupported")
    );

    let body = serde_json::json!({"v": 2, "changes": []}).to_string();
    let reply = http(cloud.addr, "/v1/changes", Some(&token), None, Some(body)).await;
    assert_eq!(
        (reply.status, error_of(&reply).as_str()),
        (422, "unsupported")
    );
    assert_eq!(stored(&cloud).await, 0);
}

async fn push_too_many_413(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let many: Vec<WireChange> = (1..=501).map(|n| node(n, DEVICE, "Ona Reed")).collect();
    let reply = push(&cloud, &token, many).await;
    assert_eq!(
        (reply.status, error_of(&reply).as_str()),
        (413, "too_large")
    );
    assert_eq!(stored(&cloud).await, 0);
}

async fn push_body_limit_413(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let changes = |text: &str| vec![node(1, DEVICE, "Ona Reed"), summary(2, 1, DEVICE, text)];
    // One byte over: the server must read it all before refusing, so it never closes mid-send.
    let fill = 16 * 1024 * 1024 + 1 - push_body(changes("")).len();
    let reply = push(&cloud, &token, changes(&"x".repeat(fill))).await;
    assert_eq!(reply.status, 413);
    assert_eq!(stored(&cloud).await, 0);
}

async fn pull_pages_with_has_more(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let all: Vec<WireChange> = (1..=600)
        .map(|n| node(n, DEVICE, &format!("Person {n}")))
        .collect();
    push(&cloud, &token, all[..500].to_vec()).await;
    push(&cloud, &token, all[500..].to_vec()).await;

    let first = pulled(&pull(&cloud, &token, 0).await);
    assert_eq!(first.changes.len(), 500);
    assert!(first.has_more);
    let second = pulled(&pull(&cloud, &token, first.next_cursor).await);
    assert_eq!(second.changes.len(), 100);
    assert!(!second.has_more);
    assert_eq!(first.changes[..], all[..500]);
    assert_eq!(second.changes[..], all[500..]);

    let after = second.next_cursor;
    let text = "y".repeat(1_500_000);
    let heavy = vec![
        node(701, DEVICE, "Teo Brandt"),
        summary(702, 701, DEVICE, &text),
        summary(703, 701, DEVICE, &text),
        summary(704, 701, DEVICE, &text),
    ];
    push(&cloud, &token, heavy.clone()).await;
    let page = pulled(&pull(&cloud, &token, after).await);
    assert_eq!(page.changes.len(), 3);
    assert!(page.has_more);
    let rest = pulled(&pull(&cloud, &token, page.next_cursor).await);
    assert_eq!(rest.changes, heavy[3..]);
    assert!(!rest.has_more);
}

async fn pull_bad_after_400(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    for path in [
        "/v1/changes",
        "/v1/changes?after=",
        "/v1/changes?after=x",
        "/v1/changes?after=-1",
        "/v1/changes?after=1&x=2",
        "/v1/changes?cursor=1",
    ] {
        let reply = http(cloud.addr, path, Some(&token), None, None).await;
        assert_eq!(reply.status, 400, "{path}");
        assert_eq!(error_of(&reply), "invalid");
    }
}

async fn changes_need_device_token(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let (revoked_id, revoked) = device_token(&cloud, "old").await;
    cloud.auth.revoke(revoked_id).await.unwrap();
    let body = push_body(basic());
    for token in [None, Some(revoked.as_str()), Some("hpd_short")] {
        let post = http(cloud.addr, "/v1/changes", token, None, Some(body.clone())).await;
        assert_eq!(post.status, 401, "{token:?}");
        assert_eq!(error_of(&post), "unauthorized");
        let get = http(cloud.addr, "/v1/changes?after=0", token, None, None).await;
        assert_eq!(get.status, 401, "{token:?}");
    }
    assert_eq!(stored(&cloud).await, 0);
    assert_eq!(pull(&cloud, &token, 0).await.status, 200);
}

async fn changes_reject_origin_403(cloud: TestCloud) {
    let token = laptop_token(&cloud).await;
    let origin = Some("http://evil.test");
    let body = Some(push_body(basic()));
    let post = http(cloud.addr, "/v1/changes", Some(&token), origin, body).await;
    assert_eq!(post.status, 403);
    let get = http(
        cloud.addr,
        "/v1/changes?after=0",
        Some(&token),
        origin,
        None,
    )
    .await;
    assert_eq!(get.status, 403);
    assert_eq!(stored(&cloud).await, 0);
}

async fn link_still_tokenless(cloud: TestCloud) {
    let body = serde_json::json!({"password": cloud.password, "name": "phone"}).to_string();
    let reply = http(cloud.addr, "/v1/link", None, None, Some(body)).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
}

both_clouds!(
    push_then_pull_round_trip,
    push_then_pull_round_trip_sqlite,
    push_then_pull_round_trip_pg
);
both_clouds!(
    push_is_idempotent,
    push_is_idempotent_sqlite,
    push_is_idempotent_pg
);
both_clouds!(
    push_rejects_whole_batch,
    push_rejects_whole_batch_sqlite,
    push_rejects_whole_batch_pg
);
both_clouds!(
    push_cloud_device_id_422,
    push_cloud_device_id_422_sqlite,
    push_cloud_device_id_422_pg
);
both_clouds!(
    push_mixed_device_ids_422,
    push_mixed_device_ids_422_sqlite,
    push_mixed_device_ids_422_pg
);
both_clouds!(
    push_missing_dependency_409,
    push_missing_dependency_409_sqlite,
    push_missing_dependency_409_pg
);
both_clouds!(
    push_unsupported_422,
    push_unsupported_422_sqlite,
    push_unsupported_422_pg
);
both_clouds!(
    push_too_many_413,
    push_too_many_413_sqlite,
    push_too_many_413_pg
);
both_clouds!(
    push_body_limit_413,
    push_body_limit_413_sqlite,
    push_body_limit_413_pg
);
both_clouds!(
    pull_pages_with_has_more,
    pull_pages_with_has_more_sqlite,
    pull_pages_with_has_more_pg
);
both_clouds!(
    pull_bad_after_400,
    pull_bad_after_400_sqlite,
    pull_bad_after_400_pg
);
both_clouds!(
    changes_need_device_token,
    changes_need_device_token_sqlite,
    changes_need_device_token_pg
);
both_clouds!(
    changes_reject_origin_403,
    changes_reject_origin_403_sqlite,
    changes_reject_origin_403_pg
);
both_clouds!(
    link_still_tokenless,
    link_still_tokenless_sqlite,
    link_still_tokenless_pg
);
