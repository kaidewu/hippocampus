use crate::replica;

use hippocampus::schemas::{LocalizeEdit, LocalizeField};
use replica::Replica;
use serde_json::json;
use uuid::Uuid;

async fn ids(r: &Replica, sql: &'static str) -> Uuid {
    sqlx::query_scalar(sql)
        .fetch_one(&r.pool().await)
        .await
        .unwrap()
}

async fn text(r: &Replica, sql: &'static str) -> String {
    sqlx::query_scalar(sql)
        .fetch_one(&r.pool().await)
        .await
        .unwrap()
}

fn edit(field: LocalizeField, id: Uuid, text: &str) -> LocalizeEdit {
    LocalizeEdit {
        field,
        id,
        text: text.to_owned(),
    }
}

const STATE: &str = "SELECT group_concat(n.name || '|' || n.name_norm || '|' || \
    coalesce(n.summary, '') || '|' || coalesce((SELECT group_concat(alias) FROM node_aliases a \
    WHERE a.node_id = n.id), '') || '|' || coalesce((SELECT note FROM edges e \
    WHERE e.src_id = n.id), ''), ';') FROM (SELECT * FROM nodes ORDER BY id) n";

#[tokio::test]
async fn localized_text_replays_on_another_replica() {
    let a = Replica::open().await;
    a.remember(json!({
        "entities": [
            {"type": "Theme", "name": "Anxiety", "summary": "Worry before meetings."},
            {"type": "Theme", "name": "Calm"}
        ],
        "links": [{"from": "Anxiety", "to": "Calm", "type": "eased_by", "note": "After a walk."}]
    }))
    .await;
    let node = ids(&a, "SELECT id FROM nodes WHERE name = 'Anxiety'").await;
    let edge = ids(&a, "SELECT id FROM edges").await;
    let edits = [
        edit(LocalizeField::Name, node, "Ansiedad"),
        edit(
            LocalizeField::Summary,
            node,
            "Preocupación antes de reuniones.",
        ),
        edit(LocalizeField::Note, edge, "Después de un paseo."),
    ];

    let dry = a.memory.localize(&edits, true).await.unwrap();
    assert_eq!(dry.changed, 3);
    assert_eq!(
        text(&a, "SELECT name FROM nodes WHERE name_norm = 'anxiety'").await,
        "Anxiety"
    );

    assert_eq!(a.memory.localize(&edits, false).await.unwrap().changed, 3);
    assert_eq!(a.memory.localize(&edits, false).await.unwrap().unchanged, 3);

    let b = Replica::open().await;
    let log: Vec<_> = a.log_after(0).await.into_iter().map(|c| c.record).collect();
    b.apply(&log).await.unwrap();
    let state = text(&a, STATE).await;
    assert!(state.contains("Ansiedad|ansiedad|Preocupación antes de reuniones.|Anxiety|Después"));
    assert_eq!(text(&b, STATE).await, state);
}

#[tokio::test]
async fn rename_onto_an_existing_name_is_reported_not_applied() {
    let a = Replica::open().await;
    a.remember(json!({"entities": [
        {"type": "Theme", "name": "Anxiety"},
        {"type": "Theme", "name": "Ansiedad"}
    ]}))
    .await;
    let node = ids(&a, "SELECT id FROM nodes WHERE name = 'Anxiety'").await;
    let report = a
        .memory
        .localize(&[edit(LocalizeField::Name, node, "Ansiedad")], false)
        .await
        .unwrap();
    assert_eq!((report.changed, report.collisions), (0, vec![1]));
}
