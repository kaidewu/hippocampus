use hippocampus::domain::{Author, DocKind, LangTag, NodeType};
use hippocampus::storage::sqlite::SqliteStorage;
use hippocampus::storage::{ChunkVector, EmbedOwner, NewDocument, NewNode, OwnerVectors, Storage};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;
use uuid::Uuid;

const DIM: usize = 384;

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

fn unit(i: usize) -> Vec<f32> {
    let mut v = vec![0.0; DIM];
    v[i] = 1.0;
    v
}

fn angled() -> Vec<f32> {
    let mut v = vec![0.0; DIM];
    v[0] = 0.6;
    v[1] = 0.8;
    v
}

fn owner(owner: EmbedOwner, id: Uuid, hash: &str, vectors: Vec<Vec<f32>>) -> OwnerVectors {
    let chunks = vectors
        .into_iter()
        .enumerate()
        .map(|(i, vector)| ChunkVector {
            start: i as u32 * 10,
            end: i as u32 * 10 + 12,
            vector,
        })
        .collect();
    OwnerVectors {
        owner,
        id,
        content_hash: hash.to_owned(),
        chunks,
    }
}

fn new_node(key: &str, name: &str, summary: Option<&str>) -> NewNode {
    NewNode {
        id: Uuid::now_v7(),
        handle_key: key.to_owned(),
        node_type: NodeType::Person,
        name: name.to_owned(),
        name_norm: name.to_lowercase(),
        summary: summary.map(str::to_owned),
        at_ms: 1_765_000_000_000,
    }
}

fn new_doc(key: &str, at_ms: i64) -> NewDocument {
    NewDocument {
        id: Uuid::now_v7(),
        handle_key: key.to_owned(),
        kind: DocKind::Journal,
        author: Author::User,
        client: "test".to_owned(),
        lang: LangTag::new("en").unwrap(),
        text: format!("text {key}"),
        text_hash: format!("hash-{key}"),
        occurred_at: None,
        at_ms,
    }
}

async fn insert(s: &SqliteStorage, nodes: &[NewNode], docs: &[NewDocument]) {
    let mut tx = s.begin_write().await.unwrap();
    for n in nodes {
        tx.insert_node(n).await.unwrap();
    }
    for d in docs {
        tx.insert_document(d).await.unwrap();
    }
    tx.commit().await.unwrap();
}

fn bits(v: &[f32]) -> Vec<u32> {
    v.iter().map(|f| f.to_bits()).collect()
}

#[tokio::test]
async fn put_load_round_trips_bit_exact() {
    let f = open().await;
    let n = new_node("aaaa", "Ana Ruiz", None);
    insert(&f.s, std::slice::from_ref(&n), &[]).await;
    let id = n.id;
    let vectors = vec![unit(3), angled(), unit(383)];
    let batch = [owner(EmbedOwner::Node, id, "h1", vectors.clone())];
    f.s.put_embeddings("v1", &batch).await.unwrap();

    let loaded = f.s.load_embeddings("v1").await.unwrap();
    assert_eq!(loaded.len(), 1);
    let o = &loaded[0];
    assert_eq!(
        (o.owner, o.id, o.content_hash.as_str()),
        (EmbedOwner::Node, id, "h1")
    );
    assert_eq!(o.chunks.len(), 3);
    for (i, c) in o.chunks.iter().enumerate() {
        assert_eq!((c.start, c.end), (i as u32 * 10, i as u32 * 10 + 12));
        assert_eq!(bits(&c.vector), bits(&vectors[i]));
    }
    assert!(f.s.load_embeddings("v2").await.unwrap().is_empty());
}

#[tokio::test]
async fn put_replaces_owner_rows() {
    let f = open().await;
    let (d, n) = (new_doc("dddd", 1), new_node("aaaa", "Ana Ruiz", None));
    insert(&f.s, std::slice::from_ref(&n), std::slice::from_ref(&d)).await;
    let (id, other) = (d.id, n.id);
    f.s.put_embeddings(
        "v1",
        &[
            owner(
                EmbedOwner::Document,
                id,
                "a",
                vec![unit(0), unit(1), unit(2)],
            ),
            owner(EmbedOwner::Node, other, "o", vec![unit(5)]),
        ],
    )
    .await
    .unwrap();
    f.s.put_embeddings("v1", &[owner(EmbedOwner::Document, id, "b", vec![unit(4)])])
        .await
        .unwrap();
    let loaded = f.s.load_embeddings("v1").await.unwrap();
    let mine = loaded.iter().find(|o| o.id == id).unwrap();
    assert_eq!((mine.chunks.len(), mine.content_hash.as_str()), (1, "b"));
    assert!(loaded.iter().any(|o| o.id == other));

    f.s.put_embeddings("v2", &[owner(EmbedOwner::Document, id, "b", vec![unit(4)])])
        .await
        .unwrap();
    let v1 = f.s.load_embeddings("v1").await.unwrap();
    assert!(v1.iter().all(|o| o.id != id));
    assert_eq!(f.s.load_embeddings("v2").await.unwrap().len(), 1);
}

#[tokio::test]
async fn embedding_writes_never_touch_change_log() {
    let f = open().await;
    let n = new_node("aaaa", "Ana Ruiz", None);
    insert(&f.s, std::slice::from_ref(&n), &[]).await;
    let pool = raw(&f).await;
    let changes = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM changes")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    let (c0, g0) = (changes().await, f.s.commit_generation());

    f.s.put_embeddings("v1", &[owner(EmbedOwner::Node, n.id, "h", vec![unit(0)])])
        .await
        .unwrap();
    f.s.put_embeddings(
        "v1",
        &[owner(EmbedOwner::Node, Uuid::now_v7(), "x", vec![unit(1)])],
    )
    .await
    .unwrap();
    assert_eq!(f.s.prune_embeddings().await.unwrap(), 0);
    assert_eq!((changes().await, f.s.commit_generation()), (c0, g0));
}

#[tokio::test]
async fn prune_removes_tombstoned_and_orphan_owners() {
    let f = open().await;
    let (n_live, n_dead) = (
        new_node("aaaa", "Ana Ruiz", None),
        new_node("bbbb", "Bo Lund", None),
    );
    let (d_live, d_dead) = (new_doc("dl", 1), new_doc("dd", 2));
    insert(
        &f.s,
        &[n_live.clone(), n_dead.clone()],
        &[d_live.clone(), d_dead.clone()],
    )
    .await;
    f.s.put_embeddings(
        "v1",
        &[
            owner(EmbedOwner::Node, n_live.id, "h", vec![unit(0)]),
            owner(EmbedOwner::Node, n_dead.id, "h", vec![unit(1)]),
            owner(EmbedOwner::Document, d_live.id, "h", vec![unit(2), unit(3)]),
            owner(
                EmbedOwner::Document,
                d_dead.id,
                "h",
                vec![unit(4), unit(5), unit(6)],
            ),
        ],
    )
    .await
    .unwrap();
    let pool = raw(&f).await;
    sqlx::query("UPDATE nodes SET deleted_at = 1 WHERE id = ?1")
        .bind(n_dead.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE documents SET deleted_at = 1 WHERE id = ?1")
        .bind(d_dead.id)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(f.s.prune_embeddings().await.unwrap(), 4);
    let ids: Vec<Uuid> =
        f.s.load_embeddings("v1")
            .await
            .unwrap()
            .iter()
            .map(|o| o.id)
            .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&n_live.id) && ids.contains(&d_live.id));
}

#[tokio::test]
async fn embed_sources_live_rows_aliases_and_doc_order() {
    let f = open().await;
    let (a, b, dead) = (
        new_node("aaaa", "Ana Ruiz", Some("potter")),
        new_node("bbbb", "Bo Lund", None),
        new_node("cccc", "Gone Person", None),
    );
    let (old, new, gone) = (
        new_doc("old", 1_000),
        new_doc("new", 2_000),
        new_doc("gone", 3_000),
    );
    insert(
        &f.s,
        &[a.clone(), b.clone(), dead.clone()],
        &[old.clone(), new.clone(), gone.clone()],
    )
    .await;
    let mut tx = f.s.begin_write().await.unwrap();
    tx.insert_alias(a.id, "Anita", "anita", 1).await.unwrap();
    tx.insert_alias(a.id, "Nan", "nan", 1).await.unwrap();
    tx.commit().await.unwrap();
    let pool = raw(&f).await;
    sqlx::query("UPDATE nodes SET deleted_at = 1 WHERE id = ?1")
        .bind(dead.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE documents SET deleted_at = 1 WHERE id = ?1")
        .bind(gone.id)
        .execute(&pool)
        .await
        .unwrap();

    let src = f.s.embed_sources().await.unwrap();
    assert_eq!(src.nodes.len(), 2);
    let na = src.nodes.iter().find(|n| n.id == a.id).unwrap();
    assert_eq!(na.name, "Ana Ruiz");
    assert_eq!(na.summary.as_deref(), Some("potter"));
    let mut al = na.aliases.clone();
    al.sort();
    assert_eq!(al, ["Anita", "Nan"]);
    let nb = src.nodes.iter().find(|n| n.id == b.id).unwrap();
    assert!(nb.summary.is_none() && nb.aliases.is_empty());
    let docs: Vec<(Uuid, &str)> = src
        .docs
        .iter()
        .map(|d| (d.id, d.text_hash.as_str()))
        .collect();
    assert_eq!(docs, [(new.id, "hash-new"), (old.id, "hash-old")]);
}

#[tokio::test]
async fn wrong_dimension_vector_is_rejected() {
    let f = open().await;
    let n = new_node("aaaa", "Ana Ruiz", None);
    insert(&f.s, std::slice::from_ref(&n), &[]).await;
    let bad = owner(EmbedOwner::Node, n.id, "h", vec![vec![0.5; 383]]);
    assert!(f.s.put_embeddings("v1", &[bad]).await.is_err());
    assert!(f.s.load_embeddings("v1").await.unwrap().is_empty());
}
