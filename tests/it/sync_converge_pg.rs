use crate::common;
use crate::replica;

use common::engines::PgEngine;
use common::{TestCloud, cloud_link, device_token, ms_timing, spawn_cloud_on, sync_service_with};
use hippocampus::domain::ThreadStatus;
use hippocampus::schemas::{LocalizeEdit, LocalizeField};
use hippocampus::services::SyncService;
use hippocampus::storage::Storage;
use hippocampus::storage::blob::BlobStore;
use hippocampus::sync::client::SyncClient;
use replica::Replica;
use serde_json::json;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

struct Device {
    r: Replica,
    sync: Arc<SyncService>,
}

async fn join(cloud: &TestCloud, name: &str) -> Device {
    let (id, token) = device_token(cloud, name).await;
    let client = SyncClient::new(&cloud_link(cloud, id, &token)).unwrap();
    let r = Replica::open().await;
    let blobs = BlobStore::beside(&r.path);
    let sync = sync_service_with(
        r.memory.clone(),
        r.storage.clone(),
        client,
        blobs,
        ms_timing(),
    );
    Device { r, sync }
}

impl Device {
    async fn cycle(&self) {
        self.sync
            .run_cycle(&CancellationToken::new())
            .await
            .unwrap();
    }

    async fn view(&self) -> (Vec<Uuid>, Vec<String>) {
        view_of(self.r.storage.as_ref()).await
    }
}

async fn view_of(storage: &dyn Storage) -> (Vec<Uuid>, Vec<String>) {
    let mut ids: Vec<Uuid> = storage
        .recall_snapshot()
        .await
        .unwrap()
        .nodes
        .iter()
        .map(|n| n.id)
        .collect();
    ids.sort();
    let mut cards = Vec::new();
    for id in &ids {
        let card = storage.node_card(*id).await.unwrap().unwrap();
        cards.push(format!("{card:?}"));
    }
    (ids, cards)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn sqlite_devices_converge_through_pg_cloud() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let a = join(&cloud, "laptop").await;
    let b = join(&cloud, "phone").await;

    a.r.remember(json!({
        "text": "Ona Reed runs the book club with Teo Brandt.",
        "entities": [
            {"type": "Person", "name": "Ona Reed", "summary": "Runs the book club."},
            {"type": "Person", "name": "Teo Brandt"}
        ],
        "links": [{"from": "Ona Reed", "type": "friend_of", "to": "Teo Brandt"}]
    }))
    .await;
    b.r.remember(json!({
        "text": "Pia Lund keeps a garden plot near Teo Brandt.",
        "entities": [
            {"type": "Person", "name": "Pia Lund", "summary": "Gardener."},
            {"type": "Person", "name": "Teo Brandt", "summary": "Tea fan."}
        ],
        "links": [{"from": "Pia Lund", "type": "neighbor_of", "to": "Teo Brandt"}]
    }))
    .await;

    for device in [&a, &b, &a, &b] {
        device.cycle().await;
    }

    let (ids_a, cards_a) = a.view().await;
    let (ids_b, cards_b) = b.view().await;
    assert!(ids_a.len() >= 3);
    assert_eq!(ids_a, ids_b);
    assert_eq!(cards_a, cards_b);
    assert_eq!(a.r.dump().await, b.r.dump().await);
    let (ids_cloud, _) = view_of(cloud.storage.as_ref()).await;
    assert_eq!(ids_a, ids_cloud);
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn rename_reaches_pg_cloud_and_other_device() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let a = join(&cloud, "laptop").await;
    let b = join(&cloud, "phone").await;
    a.r.remember(json!({"entities": [{"type": "Theme", "name": "Anxiety"}]}))
        .await;
    let (ids, _) = a.view().await;
    let edit = LocalizeEdit {
        field: LocalizeField::Name,
        id: ids[0],
        text: "Ansiedad".to_owned(),
    };
    a.r.memory.localize(&[edit], false).await.unwrap();

    a.cycle().await;
    b.cycle().await;

    let (_, cards_a) = a.view().await;
    let (_, cards_cloud) = view_of(cloud.storage.as_ref()).await;
    assert!(cards_cloud[0].contains("Ansiedad"));
    assert!(cards_cloud[0].contains("Anxiety"));
    assert_eq!(a.r.dump().await, b.r.dump().await);
    assert_eq!(cards_a, b.view().await.1);
    cloud.shutdown.cancel();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn thread_close_reaches_pg_cloud_and_other_device() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let cloud = spawn_cloud_on(&engine, dir.path()).await;
    let a = join(&cloud, "laptop").await;
    let b = join(&cloud, "phone").await;
    a.r.remember(json!({
        "text": "The roof leaks, and now it is fixed.",
        "entities": [{"type": "OpenThread", "name": "Fix the invented shed roof"}]
    }))
    .await;
    a.cycle().await;
    b.cycle().await;
    b.r.remember(json!({
        "text": "The roof is fixed.", "author": "user",
        "entities": [{"type": "OpenThread", "name": "Fix the invented shed roof", "status": "closed"}]
    }))
    .await;
    b.cycle().await;
    a.cycle().await;

    let (ids, cards) = a.view().await;
    let statement = |storage: Arc<dyn Storage>, id: Uuid| async move {
        storage.node_card(id).await.unwrap().unwrap().statement
    };
    let here = statement(a.r.storage.clone(), ids[0]).await;
    assert_eq!(here.map(|s| s.status), Some(ThreadStatus::Closed));
    assert_eq!(statement(b.r.storage.clone(), ids[0]).await, here);
    assert_eq!(statement(cloud.storage.clone(), ids[0]).await, here);
    assert_eq!(cards, b.view().await.1);
    cloud.shutdown.cancel();
}
