use crate::common;

use std::sync::Arc;

use common::engines::{StorageAll, both_engines};
use hippocampus::domain::{NodeType, fold};
use hippocampus::storage::{NewNode, WriteTx};
use uuid::Uuid;

const BASE_MS: i64 = 1_765_000_000_000;

fn uid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

async fn node(tx: &mut dyn WriteTx, n: u128, name: &str, at_ms: i64, aliases: &[&str]) {
    tx.insert_node(&NewNode {
        id: uid(n),
        handle_key: format!("n{n:03}"),
        node_type: NodeType::Person,
        name: name.into(),
        name_norm: fold(name),
        summary: None,
        at_ms,
    })
    .await
    .unwrap();
    for alias in aliases {
        assert!(
            tx.insert_alias(uid(n), alias, &fold(alias), at_ms)
                .await
                .unwrap()
        );
    }
}

async fn suggest(store: &Arc<dyn StorageAll>, text: &str, limit: u32) -> Vec<(u128, String)> {
    store
        .suggest_nodes(&fold(text), limit)
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.node.id.as_u128(), r.alias.unwrap_or_default()))
        .collect()
}

fn hits(expected: &[(u128, &str)]) -> Vec<(u128, String)> {
    expected
        .iter()
        .map(|(n, a)| (*n, (*a).to_owned()))
        .collect()
}

async fn ranks_then_ties(store: Arc<dyn StorageAll>) {
    let mut tx = store.begin_write().await.unwrap();
    let t = &mut *tx;
    node(t, 8, "Page Eight", BASE_MS, &["Bovegan"]).await;
    node(t, 7, "Novega", BASE_MS, &[]).await;
    node(t, 6, "Page Six", BASE_MS, &["Old Vega"]).await;
    node(t, 5, "Casa Vega", BASE_MS, &[]).await;
    node(t, 4, "Page Four", BASE_MS, &["Vegalia"]).await;
    node(t, 3, "Vegaline", BASE_MS, &[]).await;
    node(t, 2, "Page Two", BASE_MS, &["Vega"]).await;
    node(t, 1, "Vega", BASE_MS, &[]).await;
    node(t, 13, "Zed Vega", BASE_MS, &[]).await;
    node(t, 12, "Bar Vega", BASE_MS, &[]).await;
    node(t, 11, "Bar Vega", BASE_MS, &[]).await;
    node(t, 10, "bar vega", BASE_MS + 1, &[]).await;
    tx.commit().await.unwrap();
    let all = hits(&[
        (1, ""),
        (2, "Vega"),
        (3, ""),
        (4, "Vegalia"),
        (11, ""),
        (12, ""),
        (10, ""),
        (5, ""),
        (13, ""),
        (6, "Old Vega"),
        (7, ""),
        (8, "Bovegan"),
    ]);
    assert_eq!(suggest(&store, "vega", 50).await, all);
    assert_eq!(suggest(&store, "vega", 3).await, all[..3]);
    assert!(suggest(&store, "vega marta", 50).await.is_empty());
}

both_engines!(ranks_then_ties, ranks_then_ties_sqlite, ranks_then_ties_pg);

async fn one_row_per_page_with_the_best_match(store: Arc<dyn StorageAll>) {
    let mut tx = store.begin_write().await.unwrap();
    let t = &mut *tx;
    node(t, 1, "Orla", BASE_MS, &["Orla B", "Big Orla"]).await;
    node(t, 2, "Casa Orla", BASE_MS, &["Orlando", "Orla"]).await;
    node(t, 3, "Third", BASE_MS, &["Orlux", "Orlab"]).await;
    tx.commit().await.unwrap();
    assert_eq!(
        suggest(&store, "orla", 50).await,
        hits(&[(1, ""), (2, "Orla"), (3, "Orlab")])
    );
    assert_eq!(suggest(&store, "orl", 50).await[2], (3, "Orlab".into()));
}

both_engines!(
    one_row_per_page_with_the_best_match,
    one_row_per_page_with_the_best_match_sqlite,
    one_row_per_page_with_the_best_match_pg
);

async fn accents_scripts_and_literal_characters(store: Arc<dyn StorageAll>) {
    let mut tx = store.begin_write().await.unwrap();
    let t = &mut *tx;
    node(t, 1, "Zoë Ñandú", BASE_MS, &[]).await;
    node(t, 2, "Ωmega", BASE_MS, &["中庭"]).await;
    node(t, 3, "100% wool", BASE_MS, &[]).await;
    node(t, 4, "snake_case", BASE_MS, &[]).await;
    node(t, 5, "O'Brien", BASE_MS, &[]).await;
    node(t, 6, r"back\slash", BASE_MS, &[]).await;
    tx.commit().await.unwrap();
    for (text, want) in [
        ("ZOE NAN", (1, "")),
        ("ñandú", (1, "")),
        ("ωme", (2, "")),
        ("中", (2, "中庭")),
        ("%", (3, "")),
        ("_", (4, "")),
        ("'", (5, "")),
        ("\\", (6, "")),
    ] {
        assert_eq!(suggest(&store, text, 50).await, hits(&[want]), "{text}");
    }
}

both_engines!(
    accents_scripts_and_literal_characters,
    accents_scripts_and_literal_characters_sqlite,
    accents_scripts_and_literal_characters_pg
);

async fn forgotten_and_merged_pages_never_match(store: Arc<dyn StorageAll>) {
    let mut tx = store.begin_write().await.unwrap();
    let t = &mut *tx;
    node(t, 1, "Survivor", BASE_MS, &[]).await;
    node(t, 2, "Lumen Loser", BASE_MS, &[]).await;
    node(t, 3, "Lumen Gone", BASE_MS, &["Lumen Forgotten"]).await;
    t.set_survivor(uid(1), &[uid(1), uid(2)], BASE_MS)
        .await
        .unwrap();
    // A real merge deletes these rows, which would hide a missing filter.
    assert!(
        t.insert_alias(uid(2), "Lumen Stale", "lumen stale", BASE_MS)
            .await
            .unwrap()
    );
    t.delete_node(uid(3)).await.unwrap();
    tx.commit().await.unwrap();
    assert!(suggest(&store, "lumen", 50).await.is_empty());
}

both_engines!(
    forgotten_and_merged_pages_never_match,
    forgotten_and_merged_pages_never_match_sqlite,
    forgotten_and_merged_pages_never_match_pg
);
