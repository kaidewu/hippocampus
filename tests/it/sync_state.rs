use crate::replica;

use hippocampus::domain::change::{NodeAddAlias, NodeCreate, PAYLOAD_V};
use hippocampus::domain::{Change, ChangeRecord, NodeType};
use hippocampus::storage::Storage;
use hippocampus::sync::ApplyError;
use replica::{Replica, rec};
use serde_json::json;
use uuid::Uuid;

async fn write_two(r: &Replica) {
    r.remember(json!({
        "text": "Ona Reed joined the reading circle.",
        "entities": [{"type": "Person", "name": "Ona Reed"}]
    }))
    .await;
    r.remember(json!({
        "text": "Teo Brandt keeps bees.",
        "entities": [{"type": "Person", "name": "Teo Brandt"}]
    }))
    .await;
}

fn remote_node(n: u128, name: &str) -> ChangeRecord {
    let p = NodeCreate {
        v: PAYLOAD_V,
        node_type: NodeType::Person,
        name: name.to_owned(),
        summary: None,
        created_at: 10,
    };
    rec(n, "dev-b", 10, 0, Change::NodeCreate(Uuid::from_u128(n), p))
}

fn orphan_alias(n: u128) -> ChangeRecord {
    let p = NodeAddAlias {
        v: PAYLOAD_V,
        alias: "Pia".to_owned(),
    };
    rec(
        n,
        "dev-b",
        11,
        0,
        Change::NodeAddAlias(Uuid::from_u128(999), p),
    )
}

#[tokio::test]
async fn pending_then_mark_pushed() {
    let r = Replica::open().await;
    write_two(&r).await;
    let pending = r.storage.pending_changes(1000).await.unwrap();
    assert!(!pending.is_empty());
    assert_eq!(
        r.storage.pending_count().await.unwrap(),
        pending.len() as u64
    );
    let limited = r.storage.pending_changes(1).await.unwrap();
    assert_eq!(limited.len(), 1);
    let last = pending.last().unwrap().seq;
    let marked = r.storage.mark_pushed(last).await.unwrap();
    assert_eq!(marked, pending.len() as u64);
    assert_eq!(r.storage.pending_count().await.unwrap(), 0);
    assert!(r.storage.pending_changes(1000).await.unwrap().is_empty());
}

#[tokio::test]
async fn mark_pushed_spares_later_rows() {
    let r = Replica::open().await;
    write_two(&r).await;
    let pending = r.storage.pending_changes(1000).await.unwrap();
    let first = pending[0].seq;
    r.storage.mark_pushed(first).await.unwrap();
    let rest = r.storage.pending_changes(1000).await.unwrap();
    assert_eq!(rest.len(), pending.len() - 1);
    assert!(rest.iter().all(|c| c.seq > first));
}

#[tokio::test]
async fn applied_rows_never_pending() {
    let r = Replica::open().await;
    r.apply(&[remote_node(1, "Pia Lund")]).await.unwrap();
    assert_eq!(r.log_after(0).await.len(), 1);
    assert_eq!(r.storage.pending_count().await.unwrap(), 0);
    assert!(r.storage.pending_changes(10).await.unwrap().is_empty());
}

#[tokio::test]
async fn apply_pulled_advances_cursor_atomically() {
    let r = Replica::open().await;
    assert_eq!(r.storage.pull_cursor().await.unwrap(), 0);
    r.memory
        .apply_pulled(&[remote_node(1, "Pia Lund")], 7)
        .await
        .unwrap();
    assert_eq!(r.storage.pull_cursor().await.unwrap(), 7);

    let bad = r
        .memory
        .apply_pulled(&[remote_node(2, "Ona Reed"), orphan_alias(3)], 20)
        .await;
    assert!(matches!(bad, Err(ApplyError::MissingDependency { .. })));
    assert_eq!(r.storage.pull_cursor().await.unwrap(), 7);
    assert_eq!(r.log_after(0).await.len(), 1);
}

#[tokio::test]
async fn mark_pushed_keeps_generation() {
    let r = Replica::open().await;
    write_two(&r).await;
    let before = r.storage.commit_generation();
    let last = r
        .storage
        .pending_changes(1000)
        .await
        .unwrap()
        .pop()
        .unwrap();
    r.storage.mark_pushed(last.seq).await.unwrap();
    assert_eq!(r.storage.commit_generation(), before);
    r.memory
        .apply_pulled(&[remote_node(5, "Pia Lund")], 1)
        .await
        .unwrap();
    assert!(r.storage.commit_generation() > before);
}
