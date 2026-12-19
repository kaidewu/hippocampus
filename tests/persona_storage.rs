use hippocampus::domain::{Hlc, NodeType, PersonaSection};
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{NewNode, PersonaRow, Storage};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use uuid::Uuid;

struct Fixture {
    dir: TempDir,
    s: SqliteStorage,
}

async fn open() -> Fixture {
    let dir = TempDir::new().unwrap();
    let s = SqliteStorage::open(&dir.path().join("h.db")).await.unwrap();
    Fixture { dir, s }
}

async fn raw(f: &Fixture) -> SqlitePool {
    let opts = SqliteConnectOptions::new().filename(f.dir.path().join("h.db"));
    SqlitePool::connect_with(opts).await.unwrap()
}

fn row(section: PersonaSection, content: &str, ms: u64) -> PersonaRow {
    PersonaRow {
        section,
        content: content.to_owned(),
        updated_by: "test".to_owned(),
        rev: Hlc { ms, counter: 0 },
    }
}

fn node(key: &str, t: NodeType, name: &str, summary: Option<&str>) -> NewNode {
    NewNode {
        id: Uuid::now_v7(),
        handle_key: key.to_owned(),
        node_type: t,
        name: name.to_owned(),
        name_norm: name.to_lowercase(),
        summary: summary.map(str::to_owned),
        at_ms: 1_765_000_000_000,
    }
}

#[tokio::test]
async fn put_then_read_in_tx_and_after_commit() {
    let f = open().await;
    let mut tx = f.s.begin_write().await.unwrap();
    assert!(
        tx.persona_row(PersonaSection::Identity)
            .await
            .unwrap()
            .is_none()
    );
    let r = row(PersonaSection::Identity, "Calm.", 1_765_000_000_001);
    tx.put_persona(&r).await.unwrap();
    assert_eq!(
        tx.persona_row(PersonaSection::Identity).await.unwrap(),
        Some(r.clone())
    );
    assert!(
        f.s.persona_section(PersonaSection::Identity)
            .await
            .unwrap()
            .is_none()
    );
    tx.commit().await.unwrap();
    assert_eq!(
        f.s.persona_section(PersonaSection::Identity).await.unwrap(),
        Some(r)
    );
}

#[tokio::test]
async fn second_put_upserts_one_row() {
    let f = open().await;
    for (text, ms) in [("one", 1_765_000_000_001), ("two", 1_765_000_000_002)] {
        let mut tx = f.s.begin_write().await.unwrap();
        tx.put_persona(&row(PersonaSection::TastesLikes, text, ms))
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let got =
        f.s.persona_section(PersonaSection::TastesLikes)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        (got.content.as_str(), got.rev.ms),
        ("two", 1_765_000_000_002)
    );
    let pool = raw(&f).await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM persona")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn dropped_tx_leaves_nothing() {
    let f = open().await;
    let gen_before = f.s.commit_generation();
    let mut tx = f.s.begin_write().await.unwrap();
    tx.put_persona(&row(PersonaSection::Identity, "x", 1_765_000_000_001))
        .await
        .unwrap();
    drop(tx);
    assert!(
        f.s.persona_section(PersonaSection::Identity)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(f.s.commit_generation(), gen_before);
    let pool = raw(&f).await;
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM changes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn brief_rows_empty_db() {
    let f = open().await;
    let b = f.s.brief_rows().await.unwrap();
    assert!(b.persona.is_empty() && b.self_node.is_none() && b.terms.is_empty());
    assert_eq!((b.nodes, b.docs), (0, 0));
}

#[tokio::test]
async fn brief_rows_with_data() {
    let f = open().await;
    let mut tx = f.s.begin_write().await.unwrap();
    tx.put_persona(&row(PersonaSection::Profile, "p", 1))
        .await
        .unwrap();
    tx.put_persona(&row(PersonaSection::Identity, "i", 2))
        .await
        .unwrap();
    let me = node("a1", NodeType::Self_, "Me", Some("I am"));
    let (zed, amy, gone) = (
        node("b1", NodeType::Term, "Zed", Some("zz")),
        node("c1", NodeType::Term, "Amy", None),
        node("d1", NodeType::Term, "Gone", None),
    );
    for n in [&me, &zed, &amy, &gone] {
        tx.insert_node(n).await.unwrap();
    }
    for (id, a) in [(zed.id, "z2"), (zed.id, "z1"), (amy.id, "am")] {
        tx.insert_alias(id, a, a, 1).await.unwrap();
    }
    tx.commit().await.unwrap();
    let pool = raw(&f).await;
    sqlx::query("UPDATE nodes SET deleted_at = 5 WHERE id = ?1")
        .bind(gone.id)
        .execute(&pool)
        .await
        .unwrap();

    let b = f.s.brief_rows().await.unwrap();
    assert_eq!(b.persona.len(), 2);
    let s = b.self_node.unwrap();
    assert_eq!(
        (s.node.name.as_str(), s.summary.as_deref()),
        ("Me", Some("I am"))
    );
    let names: Vec<_> = b.terms.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Amy", "Zed"]);
    assert_eq!(b.terms[0].aliases, ["am"]);
    assert_eq!(b.terms[1].aliases, ["z1", "z2"]);
    assert_eq!(b.terms[1].summary.as_deref(), Some("zz"));
    assert_eq!((b.nodes, b.docs), (3, 0));
}

#[tokio::test]
async fn checks_reject_bad_rows() {
    let f = open().await;
    let pool = raw(&f).await;
    let ins = |key: &'static str, hlc: &'static str| {
        sqlx::query(
            "INSERT INTO persona (key, content, updated_by, updated_hlc) VALUES (?1, 'x', 't', ?2)",
        )
        .bind(key)
        .bind(hlc)
    };
    assert!(
        ins("mood", "0000000000000.00000")
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        ins("identity", "000000000000.00000")
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        ins("identity", "0000000000000.00000")
            .execute(&pool)
            .await
            .is_ok()
    );
}
