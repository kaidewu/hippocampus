use crate::replica;

use hippocampus::domain::change::{
    AttachmentAdd, BlobCreate, ConversationSet, DocumentCreate, EdgeCreate, MarkerSet,
    NodeAddAlias, NodeCreate, NodeDocumentAdd, NodeFields, NodeSet, OriginalSet, PAYLOAD_V,
    PersonaSet, Redact,
};
use hippocampus::domain::{
    AttachmentOwner, Author, Change, ChangeRecord, DocKind, EdgeType, LangTag, NodeType,
    OriginalEntity, OriginalField, PersonaSection, RedactTarget, blob_id, conversation_id,
    document_id, edge_id, handle_key, marker_id, normalize_text, persona_id, text_hash,
};
use hippocampus::schemas::{ReadInput, ReadOutput};
use hippocampus::storage::Storage;
use hippocampus::sync::ApplyError;
use replica::{Replica, rec};
use serde_json::json;
use uuid::Uuid;

fn uid(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn node(cid: u128, id: u128, device: &str, ms: u64, name: &str) -> ChangeRecord {
    let p = NodeCreate {
        v: PAYLOAD_V,
        node_type: NodeType::Person,
        name: name.to_owned(),
        summary: None,
        created_at: ms as i64,
    };
    rec(cid, device, ms, 0, Change::NodeCreate(uid(id), p))
}

fn summary(cid: u128, id: u128, device: &str, ms: u64, text: &str) -> ChangeRecord {
    let p = NodeSet {
        v: PAYLOAD_V,
        set: NodeFields {
            name: None,
            summary: Some(text.to_owned()),
            status: None,
        },
    };
    rec(cid, device, ms, 0, Change::NodeUpdate(uid(id), p))
}

fn alias(cid: u128, id: u128, device: &str, ms: u64, alias: &str) -> ChangeRecord {
    let p = NodeAddAlias {
        v: PAYLOAD_V,
        alias: alias.to_owned(),
    };
    rec(cid, device, ms, 0, Change::NodeAddAlias(uid(id), p))
}

fn doc_payload(text: &str, client: &str, created_at: i64) -> (Uuid, DocumentCreate) {
    let text = normalize_text(text);
    let hash = text_hash(&text);
    let p = DocumentCreate {
        v: PAYLOAD_V,
        kind: DocKind::Journal,
        author: Author::User,
        client: client.to_owned(),
        lang: LangTag::new("en").unwrap(),
        text,
        text_hash: hash.clone(),
        occurred_at: None,
        created_at,
    };
    (document_id(&hash), p)
}

fn doc(cid: u128, device: &str, ms: u64, text: &str, client: &str) -> (Uuid, ChangeRecord) {
    let (id, p) = doc_payload(text, client, ms as i64);
    (id, rec(cid, device, ms, 0, Change::DocumentCreate(id, p)))
}

fn link(cid: u128, device: &str, ms: u64, n: u128, d: Uuid) -> ChangeRecord {
    let p = NodeDocumentAdd {
        v: PAYLOAD_V,
        document_id: d,
    };
    rec(cid, device, ms, 0, Change::NodeDocumentAdd(uid(n), p))
}

fn edge(
    cid: u128,
    device: &str,
    ms: u64,
    ends: (u128, u128),
    note: &str,
    src_doc: Uuid,
) -> ChangeRecord {
    let ty = EdgeType::new("friend_of").unwrap();
    let id = edge_id(&uid(ends.0), &uid(ends.1), &ty);
    let p = EdgeCreate {
        v: PAYLOAD_V,
        src_id: uid(ends.0),
        dst_id: uid(ends.1),
        edge_type: ty,
        note: Some(note.to_owned()),
        source_doc_id: Some(src_doc),
        created_at: ms as i64,
    };
    rec(cid, device, ms, 0, Change::EdgeCreate(id, p))
}

async fn one_string(r: &Replica, sql: &'static str) -> String {
    let pool = r.pool().await;
    let v: String = sqlx::query_scalar(sql).fetch_one(&pool).await.unwrap();
    pool.close().await;
    v
}

async fn count(r: &Replica, sql: &'static str) -> i64 {
    let pool = r.pool().await;
    let v: i64 = sqlx::query_scalar(sql).fetch_one(&pool).await.unwrap();
    pool.close().await;
    v
}

async fn both_orders(
    base: &[ChangeRecord],
    a: &[ChangeRecord],
    b: &[ChangeRecord],
) -> (Replica, Replica) {
    let (x, y) = (Replica::open().await, Replica::open().await);
    for r in [&x, &y] {
        r.apply(base).await.unwrap();
    }
    x.apply(a).await.unwrap();
    x.apply(b).await.unwrap();
    y.apply(b).await.unwrap();
    y.apply(a).await.unwrap();
    assert_eq!(x.dump().await, y.dump().await);
    (x, y)
}

#[tokio::test]
async fn scalar_lww_by_hlc_then_device() {
    let base = [node(1, 100, "c", 1_000, "Teo Brandt")];
    let early = [summary(2, 100, "a", 2_000, "first")];
    let late = [summary(3, 100, "b", 3_000, "second")];
    let (x, _) = both_orders(&base, &early, &late).await;
    assert_eq!(one_string(&x, "SELECT summary FROM nodes").await, "second");

    let tie_a = [summary(4, 100, "a", 5_000, "from a")];
    let tie_b = [summary(5, 100, "b", 5_000, "from b")];
    let (x, _) = both_orders(&base, &tie_a, &tie_b).await;
    assert_eq!(one_string(&x, "SELECT summary FROM nodes").await, "from b");

    let local = Replica::open().await;
    local
        .remember(json!({
            "text": "Pia Lund is a friend.",
            "entities": [{"type": "Person", "name": "Pia Lund", "summary": "Local summary."}]
        }))
        .await;
    let id: Uuid = {
        let pool = local.pool().await;
        let id = sqlx::query_scalar("SELECT id FROM nodes")
            .fetch_one(&pool)
            .await;
        pool.close().await;
        id.unwrap()
    };
    let old_remote = rec(
        6,
        "z",
        1,
        0,
        Change::NodeUpdate(
            id,
            NodeSet {
                v: PAYLOAD_V,
                set: NodeFields {
                    name: None,
                    summary: Some("Remote but old.".to_owned()),
                    status: None,
                },
            },
        ),
    );
    local.apply(&[old_remote]).await.unwrap();
    assert_eq!(
        one_string(&local, "SELECT summary FROM nodes").await,
        "Local summary."
    );
}

#[tokio::test]
async fn aliases_add_wins_union() {
    let base = [node(1, 100, "c", 1_000, "Teo Brandt")];
    let a = [alias(2, 100, "a", 2_000, "Teo")];
    let b = [
        alias(3, 100, "b", 2_500, "Teddy"),
        alias(4, 100, "b", 2_600, "TEO"),
    ];
    let (x, y) = both_orders(&base, &a, &b).await;
    for r in [&x, &y] {
        let rows = one_string(
            r,
            "SELECT group_concat(alias_norm || '=' || alias, ',') FROM \
             (SELECT * FROM node_aliases ORDER BY alias_norm)",
        )
        .await;
        assert_eq!(rows, "teddy=Teddy,teo=TEO");
        let fts = one_string(r, "SELECT aliases FROM node_fts").await;
        assert_eq!(fts, "Teddy TEO");
    }
}

#[tokio::test]
async fn node_document_links_union() {
    let (d, d_create) = doc(2, "a", 1_500, "Teo and Pia went hiking.", "claude");
    let base = [node(1, 100, "c", 1_000, "Teo Brandt"), d_create];
    let a = [link(3, "a", 2_000, 100, d)];
    let b = [link(4, "b", 2_100, 100, d), link(5, "b", 2_200, 100, d)];
    let (x, _) = both_orders(&base, &a, &b).await;
    assert_eq!(count(&x, "SELECT count(*) FROM node_documents").await, 1);
    let again = x.apply(&[link(6, "c", 9_000, 100, d)]).await.unwrap();
    assert_eq!(again.applied, 1);
    assert_eq!(count(&x, "SELECT count(*) FROM node_documents").await, 1);
}

#[tokio::test]
async fn edges_deterministic_id_note_lww() {
    let (d1, d1_create) = doc(2, "a", 1_200, "First source text.", "claude");
    let (d2, d2_create) = doc(3, "a", 1_300, "Second source text.", "claude");
    let base = [
        node(1, 100, "c", 1_000, "Teo Brandt"),
        node(4, 101, "c", 1_001, "Pia Lund"),
        d1_create,
        d2_create,
    ];
    let a = [edge(5, "a", 2_000, (100, 101), "note a", d1)];
    let b = [edge(6, "b", 3_000, (100, 101), "note b", d2)];
    let (x, _) = both_orders(&base, &a, &b).await;
    let ty = EdgeType::new("friend_of").unwrap();
    let expected = edge_id(&uid(100), &uid(101), &ty);
    assert_eq!(count(&x, "SELECT count(*) FROM edges").await, 1);
    let row = one_string(
        &x,
        "SELECT hex(id) || '|' || note || '|' || created_at || '|' || hex(source_doc_id) FROM edges",
    )
    .await;
    let want = format!(
        "{}|note b|2000|{}",
        expected.simple().to_string().to_uppercase(),
        d1.simple().to_string().to_uppercase()
    );
    assert_eq!(row, want);
}

#[tokio::test]
async fn documents_immutable_deterministic_fww() {
    let (id, a) = doc(1, "a", 2_000, "Same words on two devices.", "claude");
    let (id_b, b) = doc(2, "b", 3_000, "Same words on two devices.", "codex");
    assert_eq!(id, id_b);
    let (x, _) = both_orders(&[], std::slice::from_ref(&a), &[b]).await;
    assert_eq!(count(&x, "SELECT count(*) FROM documents").await, 1);
    let row = one_string(&x, "SELECT client || '|' || created_at FROM documents").await;
    assert_eq!(row, "claude|2000");

    let mut tampered = a;
    tampered.change_id = uid(9);
    if let Change::DocumentCreate(entity, _) = &mut tampered.change {
        *entity = uid(777);
    }
    let fresh = Replica::open().await;
    let err = fresh.apply(&[tampered]).await.unwrap_err();
    assert!(matches!(err, ApplyError::Invalid { .. }));
    assert_eq!(count(&fresh, "SELECT count(*) FROM documents").await, 0);
}

fn full_batch() -> Vec<ChangeRecord> {
    let sha = "ab".repeat(32);
    let (d, d_create) = doc(2, "a", 1_100, "A calm afternoon with Pia.", "claude");
    let ty = EdgeType::new("friend_of").unwrap();
    let e = edge_id(&uid(100), &uid(101), &ty);
    vec![
        node(1, 100, "a", 1_000, "Teo Brandt"),
        node(3, 101, "a", 1_001, "Pia Lund"),
        d_create,
        summary(4, 100, "a", 1_200, "Likes tea."),
        alias(5, 100, "a", 1_300, "Teo"),
        link(6, "a", 1_400, 100, d),
        edge(7, "a", 1_500, (100, 101), "close", d),
        rec(
            8,
            "a",
            1_600,
            0,
            Change::EdgeUpdate(
                e,
                hippocampus::domain::change::EdgeSet {
                    v: PAYLOAD_V,
                    set: hippocampus::domain::change::EdgeFields {
                        note: Some("closer".to_owned()),
                    },
                },
            ),
        ),
        rec(
            9,
            "a",
            1_700,
            0,
            Change::PersonaSet(
                persona_id(PersonaSection::Identity),
                PersonaSet {
                    v: PAYLOAD_V,
                    section: PersonaSection::Identity,
                    content: "Calm and curious.".to_owned(),
                    client: "claude".to_owned(),
                    base_rev: "0000000000000.00000".to_owned(),
                },
            ),
        ),
        rec(
            10,
            "a",
            1_800,
            0,
            Change::BlobCreate(
                blob_id(&sha),
                BlobCreate {
                    v: PAYLOAD_V,
                    sha256: sha.clone(),
                    mime: "text/plain".to_owned(),
                    size: 12,
                    created_at: 1_800,
                },
            ),
        ),
        rec(
            11,
            "a",
            1_900,
            0,
            Change::AttachmentAdd(
                uid(100),
                AttachmentAdd {
                    v: PAYLOAD_V,
                    owner: AttachmentOwner::Node,
                    blob_sha256: sha.clone(),
                    caption: Some("a photo".to_owned()),
                    created_at: 1_900,
                },
            ),
        ),
        rec(
            12,
            "a",
            2_000,
            0,
            Change::ConversationSet(
                conversation_id("claude", "conv-1"),
                ConversationSet {
                    v: PAYLOAD_V,
                    client: "claude".to_owned(),
                    external_id: "conv-1".to_owned(),
                    title: "Chat".to_owned(),
                    text: "hello".to_owned(),
                    project: None,
                    started_at: Some(1),
                    ended_at: Some(2),
                    msg_count: Some(2),
                    raw_sha256: Some(sha),
                    created_at: 2_000,
                },
            ),
        ),
        rec(
            13,
            "a",
            2_100,
            0,
            Change::OriginalSet(
                uid(100),
                OriginalSet {
                    v: PAYLOAD_V,
                    entity: OriginalEntity::Node,
                    field: OriginalField::Summary,
                    lang: LangTag::new("de").unwrap(),
                    text: "Mag Tee.".to_owned(),
                    created_at: 2_100,
                },
            ),
        ),
        rec(
            14,
            "a",
            2_200,
            0,
            Change::MarkerSet(
                marker_id("migration:test"),
                MarkerSet {
                    v: PAYLOAD_V,
                    name: "migration:test".to_owned(),
                    source_sha256: "cd".repeat(32),
                },
            ),
        ),
    ]
}

#[tokio::test]
async fn reapply_is_noop() {
    let batch = full_batch();
    let r = Replica::open().await;
    let first = r.apply(&batch).await.unwrap();
    assert_eq!(first.applied as usize, batch.len());
    assert_eq!(first.duplicates, 0);
    let after_first = r.dump().await;
    assert!(after_first.contains("Calm and curious."));
    assert_eq!(count(&r, "SELECT count(*) FROM attachments").await, 1);
    let second = r.apply(&batch).await.unwrap();
    assert_eq!(second.duplicates as usize, batch.len());
    assert_eq!(second.applied, 0);
    assert_eq!(r.dump().await, after_first);
}

#[tokio::test]
async fn unsupported_and_invalid_fail_the_batch() {
    let r = Replica::open().await;
    let before = r.dump().await;

    let v2 = r#"{"v":2,"type":"Person","name":"Teo Brandt","summary":null,"created_at":1}"#;
    let err = Change::from_parts("node", "create", uid(100), v2).unwrap_err();
    assert!(matches!(
        ApplyError::from_change(uid(1), err),
        ApplyError::Unsupported { v: 2, .. }
    ));

    let (d, _) = doc(2, "a", 1_100, "Unused text.", "claude");
    let mut bad_edge = edge(3, "a", 1_500, (100, 101), "x", d);
    bad_edge.change = match bad_edge.change {
        Change::EdgeCreate(_, p) => Change::EdgeCreate(uid(999), p),
        other => other,
    };
    let invalid = [node(1, 100, "a", 1_000, "Teo Brandt"), bad_edge];
    let err = r.apply(&invalid).await.unwrap_err();
    assert!(matches!(err, ApplyError::Invalid { change_id, .. } if change_id == uid(3)));
    assert_eq!(r.dump().await, before);

    let missing = [
        node(4, 100, "a", 1_000, "Teo Brandt"),
        summary(5, 555, "a", 1_100, "ghost"),
    ];
    let err = r.apply(&missing).await.unwrap_err();
    assert!(matches!(err, ApplyError::MissingDependency { change_id } if change_id == uid(5)));
    assert_eq!(r.dump().await, before);
}

#[tokio::test]
async fn clock_observes_applied_stamps() {
    let r = Replica::open().await;
    let far = 9_000_000_000_000;
    r.apply(&[node(1, 100, "z", far, "Teo Brandt")])
        .await
        .unwrap();
    r.remember(json!({
        "text": "Pia Lund is a friend.",
        "entities": [{"type": "Person", "name": "Pia Lund"}]
    }))
    .await;
    let newest = r.log_after(0).await.last().unwrap().record.hlc;
    assert!(
        newest.ms >= far
            && newest
                > hippocampus::domain::Hlc {
                    ms: far,
                    counter: 0
                }
    );
}

fn typed_node(
    cid: u128,
    id: u128,
    device: &str,
    ms: u64,
    node_type: NodeType,
    name: &str,
) -> ChangeRecord {
    let p = NodeCreate {
        v: PAYLOAD_V,
        node_type,
        name: name.to_owned(),
        summary: None,
        created_at: ms as i64,
    };
    rec(cid, device, ms, 0, Change::NodeCreate(uid(id), p))
}

fn redact(cid: u128, device: &str, ms: u64, id: Uuid, target: RedactTarget) -> ChangeRecord {
    let p = Redact {
        v: PAYLOAD_V,
        target,
    };
    rec(cid, device, ms, 0, Change::Redact(id, p))
}

fn handle(id: u128) -> String {
    format!("n:{}", handle_key(&uid(id)))
}

async fn read_node(r: &Replica, id: u128) -> hippocampus::schemas::NodeCard {
    let input = ReadInput {
        handle: handle(id),
        offset: None,
    };
    match r.memory.read(input).await.unwrap() {
        ReadOutput::Node(card) => card,
        _ => panic!("expected a node card"),
    }
}

#[tokio::test]
async fn same_name_nodes_merge_oldest_survives() {
    let (d, d_create) = doc(2, "a", 900, "Teo met Pia at the lake.", "claude");
    let base = [node(1, 300, "c", 800, "Pia Lund"), d_create];
    let a = [node(3, 200, "a", 1_000, "Teo Brandt")];
    let b = [node(4, 100, "b", 2_000, "teo  BRANDT")];
    let (x, y) = both_orders(&base, &a, &b).await;
    for r in [&x, &y] {
        let redirect = one_string(
            r,
            "SELECT hex(loser_id) || '>' || hex(survivor_id) FROM node_redirects",
        )
        .await;
        assert_eq!(redirect, format!("{:032X}>{:032X}", 100, 200));
        assert_eq!(
            count(r, "SELECT count(*) FROM nodes WHERE deleted_at IS NOT NULL").await,
            1
        );
    }

    let later = [
        summary(5, 100, "b", 3_000, "Likes tea."),
        alias(6, 100, "b", 3_100, "Teo"),
        edge(7, "b", 3_200, (100, 300), "close", d),
        edge(8, "b", 3_300, (100, 200), "self link", d),
    ];
    x.apply(&later).await.unwrap();
    y.apply(&later).await.unwrap();
    assert_eq!(x.dump().await, y.dump().await);
    let ty = EdgeType::new("friend_of").unwrap();
    let want = format!("{}", edge_id(&uid(200), &uid(300), &ty).simple());
    let edges = one_string(&x, "SELECT group_concat(lower(hex(id)), ',') FROM edges").await;
    assert_eq!(edges, want);
    assert_eq!(
        one_string(
            &x,
            "SELECT summary FROM nodes WHERE id = x'000000000000000000000000000000c8'"
        )
        .await,
        "Likes tea."
    );

    let card = read_node(&x, 100).await;
    assert_eq!(card.name, "Teo Brandt");
    assert_eq!(card.summary.as_deref(), Some("Likes tea."));
    assert_eq!(card.aliases, vec!["Teo".to_owned()]);
    assert_eq!(card.edges.len(), 1);
    assert_eq!(card.edges[0].other_name, "Pia Lund");

    x.remember(json!({
        "text": "Teo Brandt visited again.",
        "entities": [{"ref": handle(100), "type": "Person", "summary": "Visits often."}]
    }))
    .await;
    assert_eq!(
        one_string(
            &x,
            "SELECT summary FROM nodes WHERE id = x'000000000000000000000000000000c8'"
        )
        .await,
        "Visits often."
    );
    assert_eq!(count(&x, "SELECT count(*) FROM nodes").await, 3);
}

#[tokio::test]
async fn self_nodes_merge_by_type() {
    let first = typed_node(1, 100, "a", 1_000, NodeType::Self_, "Me");
    let second = typed_node(2, 50, "b", 2_000, NodeType::Self_, "Myself Again");
    let (x, _) = both_orders(&[], &[first], &[second]).await;
    let redirect = one_string(
        &x,
        "SELECT hex(loser_id) || '>' || hex(survivor_id) FROM node_redirects",
    )
    .await;
    assert_eq!(redirect, format!("{:032X}>{:032X}", 50, 100));
    assert_eq!(
        one_string(&x, "SELECT name FROM nodes WHERE deleted_at IS NULL").await,
        "Me"
    );
}

fn attach_batch(young: u128, sha: &str, d: Uuid) -> Vec<ChangeRecord> {
    let blob = rec(
        20,
        "b",
        2_050,
        0,
        Change::BlobCreate(
            blob_id(sha),
            BlobCreate {
                v: PAYLOAD_V,
                sha256: sha.to_owned(),
                mime: "text/plain".to_owned(),
                size: 4,
                created_at: 2_050,
            },
        ),
    );
    let attach = rec(
        21,
        "b",
        2_060,
        0,
        Change::AttachmentAdd(
            uid(young),
            AttachmentAdd {
                v: PAYLOAD_V,
                owner: AttachmentOwner::Node,
                blob_sha256: sha.to_owned(),
                caption: Some("photo".to_owned()),
                created_at: 2_060,
            },
        ),
    );
    let original = rec(
        22,
        "b",
        2_070,
        0,
        Change::OriginalSet(
            uid(young),
            OriginalSet {
                v: PAYLOAD_V,
                entity: OriginalEntity::Node,
                field: OriginalField::Summary,
                lang: LangTag::new("de").unwrap(),
                text: "Mag Tee.".to_owned(),
                created_at: 2_070,
            },
        ),
    );
    vec![
        blob,
        summary(23, young, "b", 2_010, "Likes tea."),
        alias(24, young, "b", 2_020, "Teo"),
        link(25, "b", 2_030, young, d),
        edge(26, "b", 2_040, (young, 300), "close", d),
        attach,
        original,
    ]
}

#[tokio::test]
async fn survivor_flip_moves_everything() {
    let (d, d_create) = doc(2, "a", 900, "Teo met Pia at the lake.", "claude");
    let base = [node(1, 300, "c", 800, "Pia Lund"), d_create];
    let sha = "ef".repeat(32);
    let young = [node(3, 100, "b", 2_000, "Teo Brandt")]
        .into_iter()
        .chain(attach_batch(100, &sha, d))
        .collect::<Vec<_>>();
    let old = [node(4, 200, "a", 1_000, "Teo Brandt")];

    let x = Replica::open().await;
    x.apply(&base).await.unwrap();
    x.apply(&young).await.unwrap();
    let before = one_string(&x, "SELECT group_concat(hex(src_id), ',') FROM edges").await;
    assert_eq!(before, format!("{:032X}", 100));
    x.apply(&old).await.unwrap();

    let y = Replica::open().await;
    y.apply(&base).await.unwrap();
    y.apply(&old).await.unwrap();
    y.apply(&young).await.unwrap();
    assert_eq!(x.dump().await, y.dump().await);

    let ty = EdgeType::new("friend_of").unwrap();
    let want = edge_id(&uid(200), &uid(300), &ty);
    let got = one_string(&x, "SELECT lower(hex(id)) FROM edges").await;
    assert_eq!(got, want.simple().to_string());
    let s200 = format!("{:032X}", 200);
    for sql in [
        "SELECT hex(node_id) FROM node_aliases",
        "SELECT hex(node_id) FROM node_documents",
        "SELECT hex(owner_id) FROM attachments",
        "SELECT hex(entity_id) FROM originals WHERE entity = 'node'",
        "SELECT hex(src_id) FROM edges",
    ] {
        assert_eq!(one_string(&x, sql).await, s200, "{sql}");
    }
    assert_eq!(
        count(
            &x,
            "SELECT count(*) FROM stamps WHERE key = x'00000000000000000000000000000064'"
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &x,
            "SELECT count(*) FROM stamps WHERE key = x'000000000000000000000000000000c8'"
        )
        .await,
        2
    );
    assert_eq!(
        one_string(
            &x,
            "SELECT summary FROM nodes WHERE id = x'000000000000000000000000000000c8'"
        )
        .await,
        "Likes tea."
    );
}

fn persona_set(cid: u128, device: &str, ms: u64, content: &str, base_ms: u64) -> ChangeRecord {
    let base = hippocampus::domain::Hlc {
        ms: base_ms,
        counter: 0,
    };
    let p = PersonaSet {
        v: PAYLOAD_V,
        section: PersonaSection::Identity,
        content: content.to_owned(),
        client: "claude".to_owned(),
        base_rev: base.encode(),
    };
    rec(
        cid,
        device,
        ms,
        0,
        Change::PersonaSet(persona_id(PersonaSection::Identity), p),
    )
}

#[tokio::test]
async fn persona_lww_loser_in_log() {
    let a = [
        persona_set(1, "a", 1_000, "First by a.", 0),
        persona_set(2, "a", 2_000, "Second by a.", 1_000),
    ];
    let b = [persona_set(3, "b", 1_500, "Concurrent by b.", 0)];
    let (x, y) = both_orders(&[], &a, &b).await;
    for r in [&x, &y] {
        assert_eq!(
            one_string(r, "SELECT content FROM persona").await,
            "Second by a."
        );
        let losers = r
            .memory
            .persona_losers(PersonaSection::Identity)
            .await
            .unwrap();
        assert_eq!(losers.len(), 1);
        assert_eq!(losers[0].content, "Concurrent by b.");
        assert_eq!(losers[0].device_id, "b");
    }
    let empty = Replica::open().await;
    assert!(
        empty
            .memory
            .persona_losers(PersonaSection::Identity)
            .await
            .unwrap()
            .is_empty()
    );
}

async fn assert_forgotten(r: &Replica, id: u128) {
    assert_eq!(count(r, "SELECT count(*) FROM nodes").await, 0);
    assert_eq!(count(r, "SELECT count(*) FROM node_fts").await, 0);
    let pool = r.pool().await;
    let n: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM changes WHERE entity_id = ?1 AND op <> 'redact' \
         AND payload <> 'null'",
    )
    .bind(uid(id))
    .fetch_one(&pool)
    .await
    .unwrap();
    pool.close().await;
    assert_eq!(n, 0);
}

#[tokio::test]
async fn redact_wins_and_scrubs() {
    let base = [
        node(1, 100, "c", 1_000, "Teo Brandt"),
        alias(2, 100, "c", 1_100, "Teo"),
    ];
    let gone = [redact(3, "a", 2_000, uid(100), RedactTarget::Node)];
    let late_update = [summary(4, 100, "b", 3_000, "Should vanish.")];
    let (x, _) = both_orders(&base, &gone, &late_update).await;
    assert_forgotten(&x, 100).await;
    assert_eq!(
        count(&x, "SELECT count(*) FROM changes WHERE op = 'redact'").await,
        1
    );
    assert_eq!(
        count(&x, "SELECT count(*) FROM changes WHERE payload = 'null'").await,
        3
    );

    let (before, after) = (Replica::open().await, Replica::open().await);
    before
        .apply(&[
            gone[0].clone(),
            node(1, 100, "c", 1_000, "Teo Brandt"),
            alias(2, 100, "c", 1_100, "Teo"),
        ])
        .await
        .unwrap();
    after.apply(&base).await.unwrap();
    after.apply(&gone).await.unwrap();
    assert_forgotten(&before, 100).await;
    assert_eq!(before.dump().await, after.dump().await);

    let scrubbed = Change::from_parts("node", "create", uid(100), "null").unwrap();
    let from_scrubbed = Replica::open().await;
    let plain = Replica::open().await;
    from_scrubbed
        .apply(&[rec(1, "c", 1_000, 0, scrubbed), gone[0].clone()])
        .await
        .unwrap();
    plain
        .apply(&[node(1, 100, "c", 1_000, "Teo Brandt"), gone[0].clone()])
        .await
        .unwrap();
    assert_eq!(from_scrubbed.dump().await, plain.dump().await);
}

#[tokio::test]
async fn redact_document_nulls_refs_in_any_order() {
    let (d1, d1_create) = doc(2, "a", 1_200, "First source text.", "claude");
    let (d2, d2_create) = doc(3, "a", 1_300, "Second source text.", "claude");
    let base = [
        node(1, 100, "c", 1_000, "Teo Brandt"),
        node(4, 101, "c", 1_001, "Pia Lund"),
        d1_create,
        d2_create,
        link(5, "c", 1_400, 100, d1),
    ];
    let items = [
        edge(6, "a", 2_000, (100, 101), "note a", d1),
        edge(7, "b", 3_000, (100, 101), "note b", d2),
        redact(8, "a", 4_000, d1, RedactTarget::Document),
    ];
    let orders = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let mut dumps = Vec::new();
    for order in orders {
        let r = Replica::open().await;
        r.apply(&base).await.unwrap();
        for i in order {
            r.apply(std::slice::from_ref(&items[i])).await.unwrap();
        }
        assert_eq!(
            count(&r, "SELECT count(*) FROM edges WHERE source_doc_id IS NULL").await,
            1
        );
        assert_eq!(count(&r, "SELECT count(*) FROM node_documents").await, 0);
        assert_eq!(count(&r, "SELECT count(*) FROM documents").await, 1);
        assert_eq!(count(&r, "SELECT count(*) FROM doc_fts").await, 1);
        dumps.push(r.dump().await);
    }
    assert!(dumps.windows(2).all(|w| w[0] == w[1]));
}

#[tokio::test]
async fn redact_merged_survivor_revives_loser() {
    let survivor = [
        node(1, 200, "a", 1_000, "Teo Brandt"),
        alias(2, 200, "a", 1_100, "Alpha"),
        summary(3, 200, "a", 4_000, "From survivor."),
    ];
    let loser = [
        node(4, 100, "b", 2_000, "Teo Brandt"),
        alias(5, 100, "b", 2_100, "Beta"),
        summary(6, 100, "b", 2_200, "From loser."),
    ];
    let gone = redact(7, "c", 5_000, uid(200), RedactTarget::Node);

    let merged_first = Replica::open().await;
    merged_first.apply(&survivor).await.unwrap();
    merged_first.apply(&loser).await.unwrap();
    assert_eq!(
        one_string(
            &merged_first,
            "SELECT summary FROM nodes WHERE deleted_at IS NULL"
        )
        .await,
        "From survivor."
    );
    merged_first
        .apply(std::slice::from_ref(&gone))
        .await
        .unwrap();

    let early = Replica::open().await;
    early.apply(&survivor).await.unwrap();
    early.apply(std::slice::from_ref(&gone)).await.unwrap();
    early.apply(&loser).await.unwrap();

    let first = Replica::open().await;
    first.apply(std::slice::from_ref(&gone)).await.unwrap();
    first.apply(&survivor).await.unwrap();
    first.apply(&loser).await.unwrap();

    for r in [&merged_first, &early, &first] {
        assert_eq!(count(r, "SELECT count(*) FROM node_redirects").await, 0);
        assert_eq!(
            one_string(
                r,
                "SELECT hex(id) || summary FROM nodes WHERE deleted_at IS NULL"
            )
            .await,
            format!("{:032X}From loser.", 100)
        );
        assert_eq!(count(r, "SELECT count(*) FROM nodes").await, 1);
        assert_eq!(one_string(r, "SELECT aliases FROM node_fts").await, "Beta");
    }
    assert_eq!(merged_first.dump().await, early.dump().await);
    assert_eq!(merged_first.dump().await, first.dump().await);
}

fn blob_create(cid: u128, ms: u64, sha: &str) -> ChangeRecord {
    rec(
        cid,
        "a",
        ms,
        0,
        Change::BlobCreate(
            blob_id(sha),
            BlobCreate {
                v: PAYLOAD_V,
                sha256: sha.to_owned(),
                mime: "text/plain".to_owned(),
                size: 4,
                created_at: ms as i64,
            },
        ),
    )
}

fn conv_set(cid: u128, device: &str, ms: u64, sha: Option<&str>) -> ChangeRecord {
    rec(
        cid,
        device,
        ms,
        0,
        Change::ConversationSet(
            conversation_id("claude-code", "sess-1"),
            ConversationSet {
                v: PAYLOAD_V,
                client: "claude-code".to_owned(),
                external_id: "sess-1".to_owned(),
                title: "Invented session".to_owned(),
                text: format!("invented text {ms}"),
                project: None,
                started_at: None,
                ended_at: None,
                msg_count: Some(2),
                raw_sha256: sha.map(str::to_owned),
                created_at: ms as i64,
            },
        ),
    )
}

fn conv_redact(cid: u128, ms: u64) -> ChangeRecord {
    redact(
        cid,
        "a",
        ms,
        conversation_id("claude-code", "sess-1"),
        RedactTarget::Conversation,
    )
}

async fn apply_each(r: &Replica, batch: &[ChangeRecord]) {
    for c in batch {
        r.apply(std::slice::from_ref(c)).await.unwrap();
    }
}

fn permutations(items: &[ChangeRecord]) -> Vec<Vec<ChangeRecord>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut out = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let head = rest.remove(i);
        for mut tail in permutations(&rest) {
            tail.insert(0, head.clone());
            out.push(tail);
        }
    }
    out
}

#[tokio::test]
async fn conversation_redact_kills_every_raw_blob() {
    let (aa, bb) = ("aa".repeat(32), "bb".repeat(32));
    let r = Replica::open().await;
    apply_each(
        &r,
        &[
            blob_create(1, 1_000, &aa),
            conv_set(2, "a", 1_100, Some(&aa)),
            blob_create(3, 1_200, &bb),
            conv_set(4, "a", 1_300, Some(&bb)),
            conv_redact(5, 2_000),
        ],
    )
    .await;
    assert_eq!(count(&r, "SELECT count(*) FROM conversations").await, 0);
    assert_eq!(count(&r, "SELECT count(*) FROM blobs").await, 0);
    let pool = r.pool().await;
    for id in [
        conversation_id("claude-code", "sess-1"),
        blob_id(&aa),
        blob_id(&bb),
    ] {
        let tomb: i64 = sqlx::query_scalar("SELECT count(*) FROM tombstones WHERE entity_id = ?1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(tomb, 1);
        let live: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM changes WHERE entity_id = ?1 AND op <> 'redact' \
             AND payload <> 'null'",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(live, 0);
    }
    pool.close().await;
    assert!(!r.storage.purge_pending().await.unwrap());
}

#[tokio::test]
async fn late_set_after_redact_kills_its_blob() {
    let sha = "cc".repeat(32);
    let late = [
        blob_create(10, 3_000, &sha),
        conv_set(11, "b", 3_100, Some(&sha)),
    ];
    for batch in [late.to_vec(), vec![late[1].clone(), late[0].clone()]] {
        let r = Replica::open().await;
        apply_each(&r, &[conv_set(1, "a", 1_000, None), conv_redact(2, 2_000)]).await;
        apply_each(&r, &batch).await;
        assert_eq!(count(&r, "SELECT count(*) FROM conversations").await, 0);
        assert_eq!(count(&r, "SELECT count(*) FROM blobs").await, 0);
        let pool = r.pool().await;
        let tomb: i64 = sqlx::query_scalar("SELECT count(*) FROM tombstones WHERE entity_id = ?1")
            .bind(blob_id(&sha))
            .fetch_one(&pool)
            .await
            .unwrap();
        pool.close().await;
        assert_eq!(tomb, 1);
    }
}

#[tokio::test]
async fn conversation_redact_converges_in_every_order() {
    let (a, b) = ("aa".repeat(32), "bb".repeat(32));
    let batch = [
        conv_set(1, "a", 1_000, Some(&a)),
        blob_create(2, 1_100, &b),
        conv_set(3, "a", 1_200, Some(&b)),
        conv_redact(4, 2_000),
    ];
    let mut dumps = Vec::new();
    let pos = |o: &[ChangeRecord], cid: u128| {
        o.iter()
            .position(|c| c.change_id == Uuid::from_u128(cid))
            .unwrap()
    };
    for order in permutations(&batch) {
        if pos(&order, 3) < pos(&order, 2) && pos(&order, 3) < pos(&order, 4) {
            continue;
        }
        let r = Replica::open().await;
        r.apply(&[blob_create(5, 900, &a)]).await.unwrap();
        apply_each(&r, &order).await;
        assert_eq!(count(&r, "SELECT count(*) FROM conversations").await, 0);
        assert_eq!(count(&r, "SELECT count(*) FROM blobs").await, 0);
        dumps.push(r.dump().await);
    }
    assert_eq!(dumps.len(), 16);
    assert!(dumps.windows(2).all(|w| w[0] == w[1]));
}
