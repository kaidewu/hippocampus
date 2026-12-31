use crate::replica;

use hippocampus::domain::change::{
    EdgeCreate, NodeAddAlias, NodeCreate, NodeFields, NodeMerge, NodeSet, PAYLOAD_V, RENAME_V,
    Redact, STATUS_V,
};
use hippocampus::domain::{
    Change, ChangeRecord, EdgeType, NodeType, RedactTarget, ThreadStatus, edge_id, handle_key,
};
use hippocampus::storage::Storage;
use hippocampus::sync::ApplyError;
use replica::{Replica, rec};
use uuid::Uuid;

fn uid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn node(cid: u128, id: u128, d: &str, ms: u64, t: NodeType, name: &str) -> ChangeRecord {
    let p = NodeCreate {
        v: PAYLOAD_V,
        node_type: t,
        name: name.into(),
        summary: None,
        created_at: ms as i64,
    };
    rec(cid, d, ms, 0, Change::NodeCreate(uid(id), p))
}

fn summary(cid: u128, id: u128, d: &str, ms: u64, s: &str) -> ChangeRecord {
    let set = NodeFields {
        name: None,
        summary: Some(s.into()),
        status: None,
    };
    let p = NodeSet { v: PAYLOAD_V, set };
    rec(cid, d, ms, 0, Change::NodeUpdate(uid(id), p))
}

fn alias(cid: u128, id: u128, d: &str, ms: u64, a: &str) -> ChangeRecord {
    let p = NodeAddAlias {
        v: PAYLOAD_V,
        alias: a.into(),
    };
    rec(cid, d, ms, 0, Change::NodeAddAlias(uid(id), p))
}

fn edge(cid: u128, d: &str, ms: u64, s: u128, t: u128, note: &str) -> ChangeRecord {
    let ty = EdgeType::new("related_to").unwrap();
    let id = edge_id(&uid(s), &uid(t), &ty);
    let p = EdgeCreate {
        v: PAYLOAD_V,
        src_id: uid(s),
        dst_id: uid(t),
        edge_type: ty,
        note: Some(note.into()),
        source_doc_id: None,
        created_at: ms as i64,
    };
    rec(cid, d, ms, 0, Change::EdgeCreate(id, p))
}

fn merge(cid: u128, d: &str, ms: u64, loser: u128, survivor: u128) -> ChangeRecord {
    let p = NodeMerge {
        v: PAYLOAD_V,
        survivor_id: uid(survivor),
    };
    rec(cid, d, ms, 0, Change::NodeMerge(uid(loser), p))
}

fn redact(cid: u128, d: &str, ms: u64, id: u128) -> ChangeRecord {
    let p = Redact {
        v: 2,
        target: RedactTarget::Node,
    };
    rec(cid, d, ms, 0, Change::Redact(uid(id), p))
}

fn base() -> Vec<ChangeRecord> {
    vec![
        node(1, 100, "a", 1_000, NodeType::Theme, "Pottery"),
        summary(2, 100, "a", 1_500, "Pots."),
        node(3, 200, "a", 2_000, NodeType::Theme, "Ceramics"),
        summary(4, 200, "a", 2_500, "Glaze."),
        alias(5, 200, "a", 2_600, "ceramica"),
        node(6, 300, "a", 2_700, NodeType::Person, "Ivo Lind"),
        edge(7, "a", 2_800, 200, 300, "teaches"),
    ]
}

fn perms(v: Vec<ChangeRecord>) -> Vec<Vec<ChangeRecord>> {
    if v.len() <= 1 {
        return vec![v];
    }
    let mut out = Vec::new();
    for i in 0..v.len() {
        let mut rest = v.clone();
        let x = rest.remove(i);
        for mut p in perms(rest) {
            p.insert(0, x.clone());
            out.push(p);
        }
    }
    out
}

async fn run(ops: Vec<ChangeRecord>) -> (Vec<String>, Replica) {
    let mut dumps = Vec::new();
    let mut last = None;
    for p in perms(ops) {
        let r = Replica::open().await;
        r.apply(&base()).await.unwrap();
        for c in &p {
            r.apply(std::slice::from_ref(c)).await.unwrap();
        }
        dumps.push(r.dump().await);
        last = Some(r);
    }
    (dumps, last.unwrap())
}

fn concurrent() -> Vec<ChangeRecord> {
    vec![
        merge(10, "a", 5_000, 200, 100),
        alias(11, 200, "b", 5_100, "keramik"),
        edge(12, "b", 5_200, 200, 100, "same thing"),
        node(13, 400, "b", 5_300, NodeType::Theme, "Ceramics"),
    ]
}

async fn q(r: &Replica, sql: &'static str) -> Vec<String> {
    let pool = r.pool().await;
    let v: Vec<String> = sqlx::query_scalar(sql).fetch_all(&pool).await.unwrap();
    pool.close().await;
    v
}

const LIVE: &str = "SELECT name FROM nodes WHERE deleted_at IS NULL ORDER BY name";
const ALIASES: &str = "SELECT alias FROM node_aliases ORDER BY alias_norm";

fn all_equal(dumps: &[String]) {
    assert!(dumps.iter().all(|d| d == &dumps[0]), "dumps diverge");
}

#[tokio::test]
async fn merge_converges_in_every_order() {
    let (dumps, r) = run(concurrent()).await;
    assert_eq!(dumps.len(), 24);
    all_equal(&dumps);
    assert_eq!(q(&r, LIVE).await, ["Ivo Lind", "Pottery"]);
    assert_eq!(q(&r, ALIASES).await, ["ceramica", "Ceramics", "keramik"]);
    let redirects = q(&r, "SELECT hex(loser_id) FROM node_redirects").await;
    assert_eq!(redirects.len(), 2);
    assert_eq!(q(&r, "SELECT note FROM edges").await, ["teaches"]);
    let summaries = q(
        &r,
        "SELECT summary FROM nodes WHERE deleted_at IS NULL AND summary IS NOT NULL",
    )
    .await;
    assert_eq!(summaries, ["Glaze."]);
    let hit = r
        .storage
        .nodes_by_prefix(&handle_key(&uid(200)))
        .await
        .unwrap();
    assert_eq!(hit[0].id, uid(100));
}

fn rename(cid: u128, d: &str, ms: u64, id: u128, name: &str) -> ChangeRecord {
    let set = NodeFields {
        name: Some(name.to_owned()),
        summary: None,
        status: None,
    };
    let p = NodeSet { v: RENAME_V, set };
    rec(cid, d, ms, 0, Change::NodeUpdate(uid(id), p))
}

#[tokio::test]
async fn renames_and_merge_converge_on_the_survivor_name() {
    // A rename and the alias keeping the old name travel together, in that order.
    let merged = vec![merge(10, "a", 5_000, 200, 100)];
    let renamed = vec![
        rename(11, "b", 5_100, 100, "Alfarería"),
        alias(12, 100, "b", 5_101, "Pottery"),
        rename(13, "b", 5_200, 200, "Cerámica"),
        alias(14, 200, "b", 5_201, "Ceramics"),
    ];
    let mut dumps = Vec::new();
    for ops in [[&merged, &renamed], [&renamed, &merged]] {
        let r = Replica::open().await;
        r.apply(&base()).await.unwrap();
        for c in ops.into_iter().flatten() {
            r.apply(std::slice::from_ref(c)).await.unwrap();
        }
        assert_eq!(q(&r, LIVE).await, ["Alfarería", "Ivo Lind"]);
        assert_eq!(q(&r, ALIASES).await, ["Cerámica", "Ceramics", "Pottery"]);
        dumps.push(r.dump().await);
    }
    all_equal(&dumps);
}

#[tokio::test]
async fn merge_then_survivor_redact_converges() {
    let mut ops = concurrent();
    ops.push(redact(14, "c", 6_000, 100));
    let (dumps, r) = run(ops).await;
    assert_eq!(dumps.len(), 120);
    all_equal(&dumps);
    assert_eq!(q(&r, LIVE).await, ["Ceramics", "Ivo Lind"]);
    assert_eq!(q(&r, ALIASES).await, ["ceramica", "keramik"]);
}

#[tokio::test]
async fn merge_then_loser_redact_converges() {
    let mut ops = concurrent();
    ops.push(redact(14, "c", 6_000, 200));
    let (dumps, r) = run(ops).await;
    assert_eq!(dumps.len(), 120);
    all_equal(&dumps);
    assert_eq!(q(&r, LIVE).await, ["Ceramics", "Ivo Lind", "Pottery"]);
    assert!(q(&r, "SELECT alias FROM node_aliases").await.is_empty());
    assert_eq!(
        q(&r, "SELECT summary FROM nodes WHERE summary IS NOT NULL").await,
        ["Pots."]
    );
    assert!(q(&r, "SELECT note FROM edges").await.is_empty());
    let canaries = q(
        &r,
        "SELECT payload FROM changes WHERE payload LIKE '%keramik%' OR payload LIKE '%Glaze%'",
    )
    .await;
    assert!(canaries.is_empty());
}

#[tokio::test]
async fn transitive_merges_alias_every_loser_name() {
    let nodes = vec![
        node(1, 100, "a", 1_000, NodeType::Theme, "Pottery"),
        node(2, 200, "a", 2_000, NodeType::Theme, "Ceramics"),
        node(3, 300, "a", 3_000, NodeType::Theme, "Stoneware"),
    ];
    let merges = [
        merge(10, "a", 5_000, 200, 300),
        merge(11, "b", 5_100, 300, 100),
    ];
    for order in [[0, 1], [1, 0]] {
        let r = Replica::open().await;
        r.apply(&nodes).await.unwrap();
        for i in order {
            r.apply(std::slice::from_ref(&merges[i])).await.unwrap();
        }
        assert_eq!(q(&r, LIVE).await, ["Pottery"]);
        assert_eq!(q(&r, ALIASES).await, ["Ceramics", "Stoneware"]);
    }
}

#[tokio::test]
async fn merge_to_tombstoned_end_is_inert() {
    let r = Replica::open().await;
    r.apply(&base()).await.unwrap();
    r.apply(&[redact(10, "b", 6_000, 200)]).await.unwrap();
    r.apply(&[merge(11, "a", 6_100, 200, 100)]).await.unwrap();
    assert_eq!(q(&r, LIVE).await, ["Ivo Lind", "Pottery"]);
    assert!(q(&r, "SELECT alias FROM node_aliases").await.is_empty());
    assert!(
        q(&r, "SELECT hex(loser_id) FROM node_redirects")
            .await
            .is_empty()
    );
    assert_eq!(
        q(&r, "SELECT op FROM changes WHERE op = 'merge'")
            .await
            .len(),
        1
    );
}

#[tokio::test]
async fn merge_missing_end_is_missing_dependency() {
    let r = Replica::open().await;
    r.apply(&[node(1, 100, "a", 1_000, NodeType::Theme, "Pottery")])
        .await
        .unwrap();
    let err = r
        .apply(&[merge(2, "a", 2_000, 200, 100)])
        .await
        .unwrap_err();
    assert!(matches!(err, ApplyError::MissingDependency { .. }));
    let err = r
        .apply(&[merge(3, "a", 2_100, 100, 200)])
        .await
        .unwrap_err();
    assert!(matches!(err, ApplyError::MissingDependency { .. }));
}

#[tokio::test]
async fn same_name_node_after_merge_joins_component() {
    let r = Replica::open().await;
    r.apply(&base()).await.unwrap();
    r.apply(&[merge(10, "a", 5_000, 200, 100)]).await.unwrap();
    r.apply(&[node(11, 400, "b", 5_300, NodeType::Theme, "Ceramics")])
        .await
        .unwrap();
    assert_eq!(q(&r, LIVE).await, ["Ivo Lind", "Pottery"]);
    assert_eq!(q(&r, ALIASES).await, ["ceramica", "Ceramics"]);
    assert_eq!(
        q(&r, "SELECT hex(loser_id) FROM node_redirects")
            .await
            .len(),
        2
    );
}

#[tokio::test]
async fn merge_does_not_bridge_through_redacted_node() {
    let nodes = vec![
        node(1, 100, "a", 1_000, NodeType::Theme, "Pottery"),
        node(2, 200, "a", 2_000, NodeType::Theme, "Ceramics"),
        node(3, 300, "a", 3_000, NodeType::Theme, "Stoneware"),
    ];
    let ops = vec![
        merge(10, "a", 5_000, 100, 200),
        merge(11, "b", 5_100, 300, 200),
        redact(12, "c", 6_000, 200),
    ];
    let mut dumps = Vec::new();
    for p in perms(ops) {
        let r = Replica::open().await;
        r.apply(&nodes).await.unwrap();
        for c in &p {
            r.apply(std::slice::from_ref(c)).await.unwrap();
        }
        assert_eq!(q(&r, LIVE).await, ["Pottery", "Stoneware"]);
        assert!(
            q(&r, "SELECT hex(loser_id) FROM node_redirects")
                .await
                .is_empty()
        );
        assert!(q(&r, "SELECT alias FROM node_aliases").await.is_empty());
        dumps.push(r.dump().await);
    }
    all_equal(&dumps);
}

fn status(cid: u128, id: u128, d: &str, ms: u64, status: ThreadStatus) -> ChangeRecord {
    let set = NodeFields {
        status: Some(status),
        ..NodeFields::default()
    };
    let p = NodeSet { v: STATUS_V, set };
    rec(cid, d, ms, 0, Change::NodeUpdate(uid(id), p))
}

fn threads() -> Vec<ChangeRecord> {
    vec![
        node(1, 100, "a", 1_000, NodeType::OpenThread, "Fence"),
        node(3, 200, "a", 2_000, NodeType::OpenThread, "Gate"),
    ]
}

const STATED: &str = "SELECT name || ' ' || thread_status || ' ' || thread_stated_at FROM nodes \
                      WHERE thread_status IS NOT NULL ORDER BY name";
const STATUS_STAMPS: &str = "SELECT device_id FROM stamps WHERE field = 'status'";

async fn converge(base: &[ChangeRecord], orders: Vec<Vec<ChangeRecord>>) -> Replica {
    let mut dumps = Vec::new();
    let mut last = None;
    for order in orders {
        let r = Replica::open().await;
        r.apply(base).await.unwrap();
        for c in &order {
            r.apply(std::slice::from_ref(c)).await.unwrap();
        }
        dumps.push(r.dump().await);
        last = Some(r);
    }
    all_equal(&dumps);
    last.unwrap()
}

#[tokio::test]
async fn latest_statement_wins_in_every_order() {
    use ThreadStatus::{Closed, Open};
    for (first, second, want) in [
        (Closed, Open, "Fence open 5100"),
        (Open, Closed, "Fence closed 5100"),
        (Closed, Closed, "Fence closed 5100"),
    ] {
        let ops = vec![
            status(10, 100, "a", 5_000, first),
            status(11, 100, "b", 5_100, second),
        ];
        let r = converge(&threads(), perms(ops)).await;
        assert_eq!(q(&r, STATED).await, [want]);
    }
}

#[tokio::test]
async fn equal_hlc_statements_go_to_the_higher_device() {
    let ops = vec![
        status(10, 100, "b", 5_000, ThreadStatus::Open),
        status(11, 100, "a", 5_000, ThreadStatus::Closed),
    ];
    let r = converge(&threads(), perms(ops)).await;
    assert_eq!(q(&r, STATED).await, ["Fence open 5000"]);
    assert_eq!(q(&r, STATUS_STAMPS).await, ["b"]);
}

#[tokio::test]
async fn close_and_summary_edit_both_survive() {
    let ops = vec![
        status(10, 100, "a", 5_000, ThreadStatus::Closed),
        summary(11, 100, "b", 5_100, "Posts."),
    ];
    let r = converge(&threads(), perms(ops)).await;
    assert_eq!(q(&r, STATED).await, ["Fence closed 5000"]);
    assert_eq!(
        q(&r, "SELECT summary FROM nodes WHERE summary IS NOT NULL").await,
        ["Posts."]
    );
}

#[tokio::test]
async fn statement_follows_a_merge() {
    let ops = vec![
        status(10, 200, "a", 5_000, ThreadStatus::Closed),
        merge(11, "b", 5_100, 200, 100),
    ];
    let r = converge(&threads(), perms(ops)).await;
    assert_eq!(q(&r, STATED).await, ["Fence closed 5000"]);

    let ops = vec![
        status(10, 100, "a", 5_000, ThreadStatus::Closed),
        status(11, 200, "b", 5_100, ThreadStatus::Open),
        merge(12, "a", 5_200, 200, 100),
    ];
    let r = converge(&threads(), perms(ops)).await;
    assert_eq!(q(&r, STATED).await, ["Fence open 5100"]);
}

#[tokio::test]
async fn merge_into_another_type_shows_no_state_until_redacted() {
    let base = vec![
        node(1, 100, "a", 500, NodeType::Goal, "Garden"),
        node(3, 200, "a", 2_000, NodeType::OpenThread, "Gate"),
    ];
    let close = status(10, 200, "a", 5_000, ThreadStatus::Closed);
    let ops = vec![close.clone(), merge(11, "b", 5_100, 100, 200)];
    let r = converge(&base, perms(ops.clone())).await;
    assert_eq!(q(&r, LIVE).await, ["Garden"]);
    assert!(q(&r, STATED).await.is_empty());
    assert!(q(&r, STATUS_STAMPS).await.is_empty());

    let mut ops = ops;
    ops.push(redact(12, "c", 6_000, 100));
    let r = converge(&base, perms(ops)).await;
    assert_eq!(q(&r, STATED).await, ["Gate closed 5000"]);
}

#[tokio::test]
async fn redacting_the_merged_thread_drops_its_statement() {
    let ops = vec![
        status(10, 200, "a", 5_000, ThreadStatus::Closed),
        merge(11, "b", 5_100, 200, 100),
        redact(12, "c", 6_000, 200),
    ];
    let r = converge(&threads(), perms(ops)).await;
    assert!(q(&r, STATED).await.is_empty());
    assert!(q(&r, STATUS_STAMPS).await.is_empty());

    let ops = vec![
        status(10, 100, "a", 5_000, ThreadStatus::Closed),
        status(11, 200, "b", 5_100, ThreadStatus::Open),
        merge(12, "b", 5_200, 200, 100),
        redact(13, "c", 6_000, 200),
    ];
    let r = converge(&threads(), perms(ops)).await;
    assert_eq!(q(&r, STATED).await, ["Fence closed 5000"]);
}

#[tokio::test]
async fn same_name_threads_keep_the_latest_statement() {
    let a = node(1, 100, "a", 1_000, NodeType::OpenThread, "Fence");
    let b = node(2, 200, "b", 1_100, NodeType::OpenThread, "Fence");
    let close = status(10, 100, "a", 5_000, ThreadStatus::Closed);
    for (ms, want) in [(4_000, "Fence closed 5000"), (6_000, "Fence open 6000")] {
        let confirm = status(11, 200, "b", ms, ThreadStatus::Open);
        let ops = vec![a.clone(), close.clone(), b.clone(), confirm.clone()];
        let at = |p: &[ChangeRecord], c: &ChangeRecord| p.iter().position(|x| x == c);
        let orders: Vec<_> = perms(ops)
            .into_iter()
            .filter(|p| at(p, &a) < at(p, &close) && at(p, &b) < at(p, &confirm))
            .collect();
        assert_eq!(orders.len(), 6);
        let r = converge(&[], orders).await;
        assert_eq!(q(&r, LIVE).await, ["Fence"]);
        assert_eq!(q(&r, STATED).await, [want]);
    }
}
