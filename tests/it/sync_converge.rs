use crate::replica;

use hippocampus::domain::change::{PAYLOAD_V, Redact};
use hippocampus::domain::{Change, ChangeRecord, RedactTarget};
use replica::{Replica, interleavings, rec};
use serde_json::json;

const ZERO: &str = "0000000000000.00000";
const SEEDS: [u64; 2] = [0x9E37_79B9_7F4A_7C15, 0xD1B5_4A32_D192_ED03];

struct Scenario {
    a: Replica,
    b: Replica,
    base: Vec<ChangeRecord>,
    a_tail: Vec<ChangeRecord>,
    b_tail: Vec<ChangeRecord>,
    redact: ChangeRecord,
}

async fn tail_after_last(r: &Replica) -> i64 {
    r.log_after(0).await.last().unwrap().seq
}

async fn offline(r: &Replica, tag: &str, own: &str, own_alias: &str, other: &str) {
    r.remember(json!({
        "text": "Ona Reed joined us for the shared evening.",
        "entities": [{
            "type": "Person", "name": "Ona Reed", "aliases": [own_alias],
            "summary": format!("{tag}: runs the book club.")
        }]
    }))
    .await;
    r.remember(json!({
        "text": format!("{other} keeps a garden plot."),
        "entities": [{"type": "Person", "name": other, "summary": format!("{tag}: gardener.")}]
    }))
    .await;
    r.remember(json!({
        "text": "Teo Brandt works with Pia Lund.",
        "entities": [
            {"type": "Person", "name": "Teo Brandt"},
            {"type": "Person", "name": "Pia Lund"}
        ],
        "links": [{
            "from": "Teo Brandt", "type": "colleague_of", "to": "Pia Lund",
            "note": format!("{tag} note")
        }]
    }))
    .await;
    r.remember(json!({
        "text": format!("{own} stopped by."),
        "entities": [
            {"type": "Person", "name": own},
            {"type": "Person", "name": "Teo Brandt", "summary": format!("{tag}: tea fan.")}
        ],
        "links": [{"from": own, "type": "friend_of", "to": "Teo Brandt"}]
    }))
    .await;
    r.persona("identity", &format!("{tag}: identity text."), ZERO)
        .await;
}

async fn scenario() -> Scenario {
    let a = Replica::open().await;
    let b = Replica::open().await;
    a.remember(json!({
        "text": "Teo Brandt and Pia Lund are old friends.",
        "entities": [
            {"type": "Person", "name": "Teo Brandt"},
            {"type": "Person", "name": "Pia Lund"}
        ],
        "links": [{"from": "Teo Brandt", "type": "friend_of", "to": "Pia Lund", "note": "old"}]
    }))
    .await;
    let base: Vec<ChangeRecord> = a.log_after(0).await.into_iter().map(|l| l.record).collect();
    b.apply(&base).await.unwrap();
    let (seq_a, seq_b) = (tail_after_last(&a).await, tail_after_last(&b).await);

    offline(&a, "A", "Ivo Lind", "Ona", "Rune Aho").await;
    offline(&b, "B", "Sol Maki", "Ona R", "Vera Holt").await;

    let a_tail: Vec<ChangeRecord> = a
        .log_after(seq_a)
        .await
        .into_iter()
        .map(|l| l.record)
        .collect();
    let b_tail: Vec<ChangeRecord> = b
        .log_after(seq_b)
        .await
        .into_iter()
        .map(|l| l.record)
        .collect();
    let rune = a_tail
        .iter()
        .find_map(|c| match &c.change {
            Change::NodeCreate(id, p) if p.name == "Rune Aho" => Some(*id),
            _ => None,
        })
        .unwrap();
    let redact = rec(
        900,
        "c",
        a_tail
            .iter()
            .chain(&b_tail)
            .map(|c| c.hlc.ms)
            .max()
            .unwrap()
            + 1_000,
        0,
        Change::Redact(
            rune,
            Redact {
                v: PAYLOAD_V,
                target: RedactTarget::Node,
            },
        ),
    );
    Scenario {
        a,
        b,
        base,
        a_tail,
        b_tail,
        redact,
    }
}

async fn converge(s: &Scenario) {
    let into_a = [s.b_tail.clone(), vec![s.redact.clone()]].concat();
    let into_b = [s.a_tail.clone(), vec![s.redact.clone()]].concat();
    s.a.apply(&into_a).await.unwrap();
    s.b.apply(&into_b).await.unwrap();
}

#[tokio::test]
async fn two_replicas_converge() {
    let s = scenario().await;
    assert!(s.a_tail.len() >= 8 && s.b_tail.len() >= 8);
    converge(&s).await;
    let dump = s.a.dump().await;
    assert_eq!(dump, s.b.dump().await);
    for r in [&s.a, &s.b] {
        let pool = r.pool().await;
        let live: i64 = sqlx::query_scalar("SELECT count(*) FROM nodes WHERE name = 'Rune Aho'")
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        assert_eq!(live, 0);
    }
}

#[tokio::test]
async fn any_causal_order_converges() {
    let s = scenario().await;
    converge(&s).await;
    let expected = s.a.dump().await;
    assert_eq!(expected, s.b.dump().await);

    let a_seq = [s.a_tail.clone(), vec![s.redact.clone()]].concat();
    for seed in SEEDS {
        for picks in interleavings(a_seq.len(), s.b_tail.len(), 24, seed) {
            let (mut ai, mut bi) = (a_seq.iter(), s.b_tail.iter());
            let order: Vec<&ChangeRecord> = picks
                .iter()
                .map(|from_a| if *from_a { ai.next() } else { bi.next() }.unwrap())
                .collect();
            let fresh = Replica::open().await;
            fresh.apply(&s.base).await.unwrap();
            for c in order {
                fresh.apply(std::slice::from_ref(c)).await.unwrap();
            }
            assert_eq!(
                expected,
                fresh.dump().await,
                "seed {seed:#x}, picks {picks:?}"
            );
        }
    }
}

#[tokio::test]
async fn bootstrap_replay_equals_source() {
    let s = scenario().await;
    converge(&s).await;
    let full: Vec<ChangeRecord> =
        s.a.log_after(0)
            .await
            .into_iter()
            .map(|l| l.record)
            .collect();
    let fresh = Replica::open().await;
    fresh.apply(&full).await.unwrap();
    let expected = s.a.dump().await;
    assert_eq!(expected, fresh.dump().await);

    let again = fresh.apply(&full).await.unwrap();
    assert_eq!(again.applied, 0);
    assert_eq!(expected, fresh.dump().await);
}

#[tokio::test]
async fn offline_close_and_confirm_of_a_thread_converge() {
    let a = Replica::open().await;
    let b = Replica::open().await;
    let thread = |text: &str, extra: serde_json::Value| {
        let mut entity = json!({"type": "OpenThread", "name": "Fix the invented shed roof"});
        entity
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!({"text": text, "author": "user", "entities": [entity]})
    };
    a.remember(thread("The roof leaks.", json!({}))).await;
    let base: Vec<ChangeRecord> = a.log_after(0).await.into_iter().map(|l| l.record).collect();
    b.apply(&base).await.unwrap();
    let (seq_a, seq_b) = (tail_after_last(&a).await, tail_after_last(&b).await);

    a.remember(thread("The roof is fixed.", json!({"status": "closed"})))
        .await;
    b.remember(thread("Still leaking.", json!({"status": "open"})))
        .await;
    let a_tail: Vec<ChangeRecord> = a
        .log_after(seq_a)
        .await
        .into_iter()
        .map(|l| l.record)
        .collect();
    let b_tail: Vec<ChangeRecord> = b
        .log_after(seq_b)
        .await
        .into_iter()
        .map(|l| l.record)
        .collect();
    a.apply(&b_tail).await.unwrap();
    b.apply(&a_tail).await.unwrap();
    assert_eq!(a.dump().await, b.dump().await);
}
