use crate::common;

use std::collections::BTreeSet;
use std::future::Future;
use std::sync::Arc;

use common::engines::{PgEngine, StorageAll, both_engines};
use hippocampus::domain::{Author, DocKind, LangTag, NodeType, text_hash};
use hippocampus::storage::{
    DateSort, DocListFilter, NewConversation, NewDocument, NewNode, NodeListFilter, NodeSort,
    PageAt, PageKey,
};
use uuid::Uuid;

const BASE_MS: i64 = 1_765_000_000_000;
const DAY_MS: i64 = 86_400_000;

fn tick(k: i64) -> i64 {
    BASE_MS + (k % 5) * 7 * DAY_MS
}

fn uid(n: u128) -> Uuid {
    Uuid::from_u128(n.wrapping_mul(0x9e37_79b9_7f4a_7c15_f39c_c060_5ced_c835) | 1)
}

#[derive(Clone)]
struct N {
    id: Uuid,
    name: &'static str,
    norm: &'static str,
    ty: NodeType,
    at: i64,
    live: bool,
}

#[derive(Clone)]
struct D {
    id: Uuid,
    kind: DocKind,
    author: Author,
    occurred: Option<&'static str>,
    at: i64,
}

#[derive(Clone)]
struct C {
    id: Uuid,
    started: Option<i64>,
    at: i64,
}

impl D {
    fn label(&self) -> String {
        match self.occurred {
            Some(o) => o.to_owned(),
            None => chrono::DateTime::from_timestamp_millis(self.at)
                .unwrap()
                .format("%Y-%m-%d")
                .to_string(),
        }
    }
}

const NAMES: [(&str, &str, NodeType); 12] = [
    ("Alder", "alder", NodeType::Person),
    ("alder", "alder", NodeType::Person),
    ("Álder", "alder", NodeType::Place),
    ("Birch", "birch", NodeType::Person),
    ("Cedar", "cedar", NodeType::Term),
    ("Dune", "dune", NodeType::Place),
    ("Elm", "elm", NodeType::Person),
    ("Fir", "fir", NodeType::Term),
    ("Ωmega", "ωmega", NodeType::Person),
    ("中庭", "中庭", NodeType::Place),
    ("Ash", "ash", NodeType::Person),
    ("Merged Loser", "merged loser", NodeType::Person),
];

const OCCURRED: [Option<&str>; 6] = [
    Some("2026"),
    Some("2026-03"),
    Some("2026-03-14"),
    Some("2025-12-31"),
    None,
    None,
];

struct Fixture {
    nodes: Vec<N>,
    docs: Vec<D>,
    convs: Vec<C>,
}

async fn seed(store: &Arc<dyn StorageAll>) -> Fixture {
    let kinds = [DocKind::Reflection, DocKind::Journal, DocKind::Analysis];
    let authors = [Author::User, Author::Agent];
    let nodes: Vec<N> = NAMES
        .iter()
        .enumerate()
        .map(|(i, (name, norm, ty))| N {
            id: uid(i as u128 + 1),
            name,
            norm,
            ty: *ty,
            at: tick(i as i64 * 2),
            live: *name != "Merged Loser",
        })
        .collect();
    let docs: Vec<D> = (0..30)
        .map(|i| D {
            id: uid(100 + i as u128),
            kind: kinds[i % 3],
            author: authors[(i / 3) % 2],
            occurred: OCCURRED[i % 6],
            at: tick(i as i64 / 2),
        })
        .collect();
    let convs: Vec<C> = (0..11)
        .map(|i| C {
            id: uid(300 + i as u128),
            started: (i % 3 != 0).then(|| tick(i as i64 / 2)),
            at: tick(i as i64 + 1),
        })
        .collect();
    let mut tx = store.begin_write().await.unwrap();
    for (i, n) in nodes.iter().enumerate() {
        tx.insert_node(&NewNode {
            id: n.id,
            handle_key: format!("n{i:03}"),
            node_type: n.ty,
            name: n.name.into(),
            name_norm: n.norm.into(),
            summary: (i % 2 == 0).then(|| format!("summary {i}")),
            at_ms: n.at,
        })
        .await
        .unwrap();
    }
    for (i, d) in docs.iter().enumerate() {
        let text = format!("invented document {i}\nsecond line");
        tx.insert_document(&NewDocument {
            id: d.id,
            handle_key: format!("d{i:03}"),
            kind: d.kind,
            author: d.author,
            client: "test".into(),
            lang: LangTag::new("en").unwrap(),
            text_hash: text_hash(&text),
            text,
            occurred_at: d.occurred.map(str::to_owned),
            at_ms: d.at,
        })
        .await
        .unwrap();
    }
    for (i, c) in convs.iter().enumerate() {
        tx.insert_conversation(&NewConversation {
            id: c.id,
            client: "test".into(),
            external_id: format!("session-{i}"),
            title: format!("Invented session {i}"),
            text: format!("### 🧑 User\n\nhello {i}\n"),
            project: (i % 2 == 0).then(|| "invented".into()),
            started_at: c.started,
            ended_at: None,
            msg_count: (i % 4 != 0).then_some(i as i64),
            raw_sha256: None,
            at_ms: c.at,
        })
        .await
        .unwrap();
    }
    let (survivor, loser) = (nodes[0].id, nodes[11].id);
    tx.set_survivor(survivor, &[survivor, loser], BASE_MS)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    Fixture { nodes, docs, convs }
}

async fn walk<T, Fut>(
    fetch: impl Fn(PageAt) -> Fut,
    key: impl Fn(&T) -> PageKey,
    id: impl Fn(&T) -> Uuid,
    expected: &[Uuid],
) where
    Fut: Future<Output = Vec<T>>,
{
    let (mut at, mut got, mut tail) = (PageAt::First, Vec::new(), None);
    for _ in 0..100 {
        let rows = fetch(at).await;
        let Some(last) = rows.last() else { break };
        tail = Some(key(last));
        at = PageAt::After(tail.clone().unwrap());
        got.extend(rows.iter().map(&id));
    }
    assert_eq!(got, expected, "forward walk");
    let Some(tail) = tail else { return };
    let mut back = Vec::new();
    let mut at = PageAt::Before(tail);
    for _ in 0..100 {
        let rows = fetch(at).await;
        let Some(last) = rows.last() else { break };
        at = PageAt::Before(key(last));
        back.extend(rows.iter().map(&id));
    }
    back.reverse();
    back.push(*expected.last().unwrap());
    assert_eq!(back, expected, "backward walk");
}

fn node_expected(fx: &Fixture, ty: Option<NodeType>, sort: NodeSort) -> Vec<Uuid> {
    let mut v: Vec<&N> = fx
        .nodes
        .iter()
        .filter(|n| n.live && ty.is_none_or(|t| t == n.ty))
        .collect();
    match sort {
        NodeSort::Name => v.sort_by_key(|n| (n.norm, n.at, n.id)),
        NodeSort::Newest => v.sort_by_key(|n| std::cmp::Reverse((n.at, n.id))),
        NodeSort::Oldest => v.sort_by_key(|n| (n.at, n.id)),
    }
    v.iter().map(|n| n.id).collect()
}

fn doc_matches(d: &D, f: &DocListFilter) -> bool {
    let label = d.label();
    f.kind.is_none_or(|k| k == d.kind)
        && f.author.is_none_or(|a| a == d.author)
        && f.from
            .as_ref()
            .is_none_or(|from| format!("{label}~") >= *from)
        && f.to.as_ref().is_none_or(|to| label <= *to)
}

fn doc_expected(fx: &Fixture, f: &DocListFilter, sort: DateSort) -> Vec<Uuid> {
    let mut v: Vec<&D> = fx.docs.iter().filter(|d| doc_matches(d, f)).collect();
    v.sort_by_key(|d| (d.label(), d.at, d.id));
    if sort == DateSort::Newest {
        v.reverse();
    }
    v.iter().map(|d| d.id).collect()
}

fn conv_expected(fx: &Fixture) -> Vec<Uuid> {
    let mut v: Vec<&C> = fx.convs.iter().collect();
    v.sort_by_key(|c| std::cmp::Reverse((c.started.unwrap_or(c.at), c.id)));
    v.iter().map(|c| c.id).collect()
}

fn doc_filters() -> Vec<DocListFilter> {
    let range = |from: &str, to: &str| DocListFilter {
        from: Some(from.into()),
        to: Some(to.into()),
        ..Default::default()
    };
    vec![
        DocListFilter::default(),
        DocListFilter {
            kind: Some(DocKind::Journal),
            ..Default::default()
        },
        DocListFilter {
            author: Some(Author::Agent),
            kind: Some(DocKind::Analysis),
            ..Default::default()
        },
        range("2026-03-10", "2026-03-20"),
        range("2025-12-01", "2025-12-31"),
    ]
}

async fn walks_match_reference_order(store: Arc<dyn StorageAll>) {
    let fx = seed(&store).await;
    let s = &*store;
    for ty in [None, Some(NodeType::Person)] {
        for sort in [NodeSort::Name, NodeSort::Newest, NodeSort::Oldest] {
            let f = hippocampus::storage::NodeListFilter { node_type: ty };
            let f = &f;
            walk(
                |at| async move { s.list_nodes(f, sort, &at, 2).await.unwrap().rows },
                |r| PageKey {
                    ms: r.created_at,
                    id: r.node.id,
                    text: (sort == NodeSort::Name).then(|| r.name_norm.clone()),
                },
                |r| r.node.id,
                &node_expected(&fx, ty, sort),
            )
            .await;
        }
    }
    for f in &doc_filters() {
        for sort in [DateSort::Newest, DateSort::Oldest] {
            walk(
                |at| async move { s.list_documents(f, sort, &at, 2).await.unwrap().rows },
                |r| PageKey {
                    ms: r.created_at,
                    id: r.doc.id,
                    text: Some(r.doc.date_label.clone()),
                },
                |r| r.doc.id,
                &doc_expected(&fx, f, sort),
            )
            .await;
        }
    }
    walk(
        |at| async move { s.list_conversations(&at, 2).await.unwrap().rows },
        |r| PageKey {
            ms: r.sort_ms,
            id: r.id,
            text: None,
        },
        |r| r.id,
        &conv_expected(&fx),
    )
    .await;
}

both_engines!(
    walks_match_reference_order,
    walks_match_reference_order_sqlite,
    walks_match_reference_order_pg
);

async fn doc_date_overlap(store: Arc<dyn StorageAll>) {
    seed(&store).await;
    let cases: [(&str, &str, &[&str]); 4] = [
        (
            "2026-03-10",
            "2026-03-20",
            &["2026", "2026-03", "2026-03-14"],
        ),
        ("2026-03-15", "2026-12-31", &["2026", "2026-03"]),
        (
            "2025-12-01",
            "2025-12-31",
            &[
                "2025-12-06",
                "2025-12-13",
                "2025-12-20",
                "2025-12-27",
                "2025-12-31",
            ],
        ),
        ("2026-01-01", "2026-01-31", &["2026", "2026-01-03"]),
    ];
    for (from, to, want) in cases {
        let f = DocListFilter {
            from: Some(from.into()),
            to: Some(to.into()),
            ..Default::default()
        };
        let page = store
            .list_documents(&f, DateSort::Newest, &PageAt::First, 100)
            .await
            .unwrap();
        let got: BTreeSet<String> = page.rows.iter().map(|r| r.doc.date_label.clone()).collect();
        let want: BTreeSet<String> = want.iter().map(|s| s.to_string()).collect();
        assert_eq!(got, want, "{from}..{to}");
        assert_eq!(page.total, page.rows.len() as u64);
    }
}

both_engines!(
    doc_date_overlap,
    doc_date_overlap_sqlite,
    doc_date_overlap_pg
);

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn pg_database_collation_is_not_c() {
    use sqlx::ConnectOptions;
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let mut conn = engine.options().connect().await.unwrap();
    let collate: String =
        sqlx::query_scalar("SELECT datcollate FROM pg_database WHERE datname = current_database()")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    assert_ne!(collate, "C");
}

fn doc_key(r: &hippocampus::storage::DocListRow) -> PageKey {
    PageKey {
        ms: r.created_at,
        id: r.doc.id,
        text: Some(r.doc.date_label.clone()),
    }
}

async fn insert_between_pages_no_duplicate(store: Arc<dyn StorageAll>) {
    let fx = seed(&store).await;
    let f = DocListFilter::default();
    let expected = doc_expected(&fx, &f, DateSort::Newest);
    let first = store
        .list_documents(&f, DateSort::Newest, &PageAt::First, 5)
        .await
        .unwrap();
    let mut tx = store.begin_write().await.unwrap();
    let text = "newest invented document";
    tx.insert_document(&NewDocument {
        id: uid(999),
        handle_key: "d999".into(),
        kind: DocKind::Journal,
        author: Author::User,
        client: "test".into(),
        lang: LangTag::new("en").unwrap(),
        text: text.into(),
        text_hash: text_hash(text),
        occurred_at: Some("2099-01-01".into()),
        at_ms: BASE_MS,
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let after = PageAt::After(doc_key(first.rows.last().unwrap()));
    let second = store
        .list_documents(&f, DateSort::Newest, &after, 5)
        .await
        .unwrap();
    let ids: Vec<Uuid> = second.rows.iter().map(|r| r.doc.id).collect();
    assert_eq!(ids, expected[5..10]);
}

both_engines!(
    insert_between_pages_no_duplicate,
    insert_between_pages_no_duplicate_sqlite,
    insert_between_pages_no_duplicate_pg
);

async fn hard_deleted_anchor_still_pages(store: Arc<dyn StorageAll>) {
    let fx = seed(&store).await;
    let f = DocListFilter::default();
    let expected = doc_expected(&fx, &f, DateSort::Newest);
    let first = store
        .list_documents(&f, DateSort::Newest, &PageAt::First, 5)
        .await
        .unwrap();
    let anchor = first.rows.last().unwrap();
    let mut tx = store.begin_write().await.unwrap();
    tx.delete_document(anchor.doc.id).await.unwrap();
    tx.commit().await.unwrap();
    let next = store
        .list_documents(&f, DateSort::Newest, &PageAt::After(doc_key(anchor)), 5)
        .await
        .unwrap();
    let ids: Vec<Uuid> = next.rows.iter().map(|r| r.doc.id).collect();
    assert_eq!(ids, expected[5..10]);
}

both_engines!(
    hard_deleted_anchor_still_pages,
    hard_deleted_anchor_still_pages_sqlite,
    hard_deleted_anchor_still_pages_pg
);

async fn soft_deleted_nodes_excluded(store: Arc<dyn StorageAll>) {
    let fx = seed(&store).await;
    let f = NodeListFilter::default();
    let page = store
        .list_nodes(&f, NodeSort::Name, &PageAt::First, 100)
        .await
        .unwrap();
    let loser = fx.nodes.iter().find(|n| !n.live).unwrap().id;
    assert!(page.rows.iter().all(|r| r.node.id != loser));
    assert_eq!(page.rows.len(), 11);
    assert_eq!(page.total, 11);
}

both_engines!(
    soft_deleted_nodes_excluded,
    soft_deleted_nodes_excluded_sqlite,
    soft_deleted_nodes_excluded_pg
);

async fn totals_ignore_cursor(store: Arc<dyn StorageAll>) {
    let fx = seed(&store).await;
    let f = DocListFilter {
        kind: Some(DocKind::Journal),
        ..Default::default()
    };
    let want = doc_expected(&fx, &f, DateSort::Newest).len() as u64;
    let first = store
        .list_documents(&f, DateSort::Newest, &PageAt::First, 2)
        .await
        .unwrap();
    let after = PageAt::After(doc_key(first.rows.last().unwrap()));
    let second = store
        .list_documents(&f, DateSort::Newest, &after, 2)
        .await
        .unwrap();
    assert_eq!((first.total, second.total), (want, want));
    let convs = store.list_conversations(&PageAt::First, 3).await.unwrap();
    assert_eq!((convs.rows.len(), convs.total), (3, 11));
}

both_engines!(
    totals_ignore_cursor,
    totals_ignore_cursor_sqlite,
    totals_ignore_cursor_pg
);

async fn conversation_detail_and_missing(store: Arc<dyn StorageAll>) {
    let fx = seed(&store).await;
    let c = &fx.convs[1];
    let (row, text) = store.conversation(c.id).await.unwrap().unwrap();
    assert_eq!(row.external_id, "session-1");
    assert_eq!(row.sort_ms, c.started.unwrap_or(c.at));
    assert_eq!(text, "### 🧑 User\n\nhello 1\n");
    assert!(store.conversation(uid(4242)).await.unwrap().is_none());
}

both_engines!(
    conversation_detail_and_missing,
    conversation_detail_and_missing_sqlite,
    conversation_detail_and_missing_pg
);
