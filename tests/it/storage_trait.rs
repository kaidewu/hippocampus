use crate::common;

use std::{sync::Arc, time::Duration};

use common::engines::{Engine, PgEngine, StorageAll, both_engines};
use hippocampus::domain::change::{
    AttachmentAdd, ConversationSet, EdgeCreate, MarkerSet, NodeMerge, PersonaSet, Redact,
};
use hippocampus::domain::{
    AttachmentOwner, EdgeType, HandleKind, OriginalEntity, OriginalField, PersonaSection,
    RedactTarget, Stamp, StampField, StampRule, ThreadStatement, ThreadStatus, blob_id, persona_id,
};
use hippocampus::domain::{
    Author, Change, ChangeRecord, DocKind, Hlc, LangTag, NodeType, marker_id, text_hash,
};
use hippocampus::storage::{
    ChunkVector, EdgeDir, EmbedOwner, NewAttachment, NewBlob, NewConversation, NewDocument,
    NewEdge, NewNode, NewOriginal, NewToken, OwnerVectors, PersonaRow, Purge, RevokeOutcome,
    Storage, TableCounts,
};
use uuid::Uuid;

fn node(key: &str, name: &str, summary: Option<&str>) -> NewNode {
    NewNode {
        id: Uuid::now_v7(),
        handle_key: key.into(),
        node_type: NodeType::Person,
        name: name.into(),
        name_norm: name.to_lowercase(),
        summary: summary.map(str::to_owned),
        at_ms: 1_765_000_000_000,
    }
}

fn document(key: &str, text: &str) -> NewDocument {
    NewDocument {
        id: Uuid::now_v7(),
        handle_key: key.into(),
        kind: DocKind::Journal,
        author: Author::User,
        client: "test".into(),
        lang: LangTag::new("en").unwrap(),
        text: text.into(),
        text_hash: text_hash(text),
        occurred_at: None,
        at_ms: 1_765_000_000_000,
    }
}

fn marker(name: &str, ms: u64) -> ChangeRecord {
    record(
        Change::MarkerSet(
            marker_id(name),
            MarkerSet {
                v: 1,
                name: name.into(),
                source_sha256: text_hash("invented source"),
            },
        ),
        ms,
    )
}

fn record(change: Change, ms: u64) -> ChangeRecord {
    ChangeRecord {
        change_id: Uuid::now_v7(),
        device_id: "dev-a".into(),
        hlc: Hlc { ms, counter: 0 },
        change,
    }
}

fn edge(src: Uuid, dst: Uuid, doc: Uuid) -> NewEdge {
    NewEdge {
        id: Uuid::now_v7(),
        src,
        dst,
        edge_type: "knows".into(),
        note: None,
        source_doc_id: Some(doc),
        at_ms: 1,
    }
}

async fn graph_reads(store: Arc<dyn StorageAll>) {
    let n = node("aaaab111", "Kiln Keeper", Some("Glazes"));
    let mut other = node("aaaac111", "Workshop", None);
    other.node_type = NodeType::Self_;
    let d = document("dddd1111", "Fired a kiln\nSecond line");
    let e = edge(n.id, other.id, d.id);
    assert_eq!(store.device_id(), "cloud");
    let mut tx = store.begin_write().await.unwrap();
    assert!(tx.self_node().await.unwrap().is_none());
    assert!(!tx.document_exists(d.id).await.unwrap());
    tx.insert_node(&n).await.unwrap();
    tx.insert_node(&other).await.unwrap();
    assert_eq!(tx.self_node().await.unwrap().unwrap().id, other.id);
    assert_eq!(tx.nodes_by_prefix("aaaa").await.unwrap().len(), 2);
    assert!(tx.insert_alias(n.id, "Potter", "potter", 1).await.unwrap());
    assert!(
        !tx.insert_alias(n.id, "Different", "potter", 2)
            .await
            .unwrap()
    );
    assert_eq!(tx.alias_norms(n.id).await.unwrap(), ["potter"]);
    for norm in ["kiln keeper", "potter"] {
        assert_eq!(
            tx.find_by_norm(NodeType::Person, norm)
                .await
                .unwrap()
                .unwrap()
                .id,
            n.id
        );
    }
    tx.set_node_summary(n.id, "Porcelain", 2).await.unwrap();
    assert_eq!(
        tx.node_summary(n.id).await.unwrap().as_deref(),
        Some("Porcelain")
    );
    tx.insert_document(&d).await.unwrap();
    assert!(tx.document_exists(d.id).await.unwrap());
    assert!(tx.link_node_document(n.id, d.id, 1).await.unwrap());
    assert!(!tx.link_node_document(n.id, d.id, 2).await.unwrap());
    tx.insert_edge(&e).await.unwrap();
    assert_eq!(tx.edge_note(e.id).await.unwrap(), Some(None));
    tx.set_edge_note(e.id, "Shares a kiln", 2).await.unwrap();
    assert!(store.document(d.id).await.unwrap().is_none());
    assert_eq!(store.commit_generation(), 0);
    tx.commit().await.unwrap();

    assert_eq!(store.commit_generation(), 1);
    assert_eq!(store.nodes_by_prefix("aaaab").await.unwrap()[0].id, n.id);
    assert_eq!(store.documents_by_prefix("dddd").await.unwrap()[0].id, d.id);
    assert_eq!(
        store
            .shortest_handles(HandleKind::Node, &[n.handle_key])
            .await
            .unwrap(),
        ["n:aaaab1"]
    );
    assert_eq!(store.document_nodes(d.id).await.unwrap()[0].id, n.id);
    let row = store.document(d.id).await.unwrap().unwrap();
    assert_eq!(row.doc.date_label, "2025-12-06");
    assert_eq!(row.text, d.text);
    let card = store.node_card(n.id).await.unwrap().unwrap();
    assert_eq!(card.aliases, ["Potter"]);
    assert_eq!(card.summary.as_deref(), Some("Porcelain"));
    assert_eq!(card.docs[0].first_line, "Fired a kiln");
    assert_eq!(
        (card.edges[0].dir, card.edges[0].other.id),
        (EdgeDir::Out, other.id)
    );
    assert_eq!(card.edges[0].note.as_deref(), Some("Shares a kiln"));
    let incoming = store.node_card(other.id).await.unwrap().unwrap();
    assert_eq!(
        (incoming.edges[0].dir, incoming.edges[0].other.id),
        (EdgeDir::In, n.id)
    );
    let snapshot = store.recall_snapshot().await.unwrap();
    assert_eq!(snapshot.nodes.len(), 2);
    assert!(
        snapshot
            .norms
            .iter()
            .any(|r| r.norm == "potter" && r.node_id == n.id)
    );
    assert_eq!(
        (snapshot.edges[0].src, snapshot.edges[0].dst),
        (n.id, other.id)
    );
    assert_eq!(
        (snapshot.links[0].node_id, snapshot.links[0].doc_id),
        (n.id, d.id)
    );
    assert_eq!(snapshot.docs[0].doc.id, d.id);
}
both_engines!(graph_reads, graph_reads_sqlite, graph_reads_pg);

async fn snapshot_doc_meta(store: Arc<dyn StorageAll>) {
    let metas = [
        ("m001", Author::User, "cli-a", "en"),
        ("m002", Author::Agent, "cli-b", "es"),
        ("m003", Author::Agent, "cli-a", "und"),
    ];
    let mut tx = store.begin_write().await.unwrap();
    for (key, author, client, lang) in metas {
        let mut d = document(key, &format!("invented body {key}"));
        d.author = author;
        d.client = client.into();
        d.lang = LangTag::new(lang).unwrap();
        tx.insert_document(&d).await.unwrap();
    }
    tx.commit().await.unwrap();
    let mut got: Vec<_> = store
        .recall_snapshot()
        .await
        .unwrap()
        .docs
        .into_iter()
        .map(|d| (d.doc.handle_key, d.author, d.client, d.lang))
        .collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    let want: Vec<_> = metas
        .into_iter()
        .map(|(k, a, c, l)| (k.to_owned(), a, c.to_owned(), LangTag::new(l).unwrap()))
        .collect();
    assert_eq!(got, want);
}
both_engines!(
    snapshot_doc_meta,
    snapshot_doc_meta_sqlite,
    snapshot_doc_meta_pg
);

async fn fts_rank_and_phrase(store: Arc<dyn StorageAll>) {
    let name = node("aaaa", "Amber Workshop", None);
    let alias = node("bbbb", "Pottery", None);
    let summary = node("cccc", "Clay", Some("makes amber glaze"));
    let d = document("dddd", "amber glaze for clay");
    let mut tx = store.begin_write().await.unwrap();
    for n in [&name, &alias, &summary] {
        tx.insert_node(n).await.unwrap();
    }
    tx.insert_alias(alias.id, "Amber", "amber", 1)
        .await
        .unwrap();
    tx.insert_document(&d).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        store.fts_nodes(&["amber".into()], 2).await.unwrap(),
        [name.id, alias.id]
    );
    assert_eq!(
        store
            .fts_documents(
                &["unmatched".into(), "amber glaze".into(), "!!!".into()],
                10
            )
            .await
            .unwrap(),
        [d.id]
    );
    assert!(
        store
            .fts_documents(&["amber clay".into(), "a\"b & |".into()], 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(store.fts_documents(&[], 10).await.unwrap().is_empty());
    assert!(store.fts_nodes(&[], 10).await.unwrap().is_empty());
    assert!(
        store
            .fts_nodes(&["!!!".into()], 10)
            .await
            .unwrap()
            .is_empty()
    );
}
both_engines!(
    fts_rank_and_phrase,
    fts_rank_and_phrase_sqlite,
    fts_rank_and_phrase_pg
);

async fn auth_lifecycle(store: Arc<dyn StorageAll>) {
    let first_phc = "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNo";
    let changed_phc = "$argon2id$v=19$m=19456,t=2,p=1$b3RoZXI$b3RoZXJoYXNo";
    assert_eq!(store.admin_phc().await.unwrap(), None);
    assert!(store.insert_admin_if_absent(first_phc, 1).await.unwrap());
    assert!(!store.insert_admin_if_absent(changed_phc, 2).await.unwrap());
    assert_eq!(store.admin_phc().await.unwrap().as_deref(), Some(first_phc));
    store.set_admin(changed_phc, 3).await.unwrap();
    assert_eq!(
        store.admin_phc().await.unwrap().as_deref(),
        Some(changed_phc)
    );
    let first = NewToken {
        token_id: Uuid::now_v7(),
        digest: [1; 32],
        name: "one".into(),
        created_at: 4,
    };
    let second = NewToken {
        token_id: Uuid::now_v7(),
        digest: [2; 32],
        name: "two".into(),
        created_at: 5,
    };
    assert!(store.active_token(&first.digest).await.unwrap().is_none());
    store.insert_token(&second).await.unwrap();
    store.insert_token(&first).await.unwrap();
    assert!(store.active_token(&first.digest).await.unwrap().is_some());
    assert_eq!(
        store.revoke_token(first.token_id, 6).await.unwrap(),
        RevokeOutcome::Revoked
    );
    assert_eq!(
        store.revoke_token(first.token_id, 7).await.unwrap(),
        RevokeOutcome::AlreadyRevoked
    );
    assert_eq!(
        store.revoke_token(Uuid::nil(), 7).await.unwrap(),
        RevokeOutcome::NotFound
    );
    assert!(store.active_token(&first.digest).await.unwrap().is_none());
    assert!(store.active_token(&second.digest).await.unwrap().is_some());
    let tokens = store.list_tokens().await.unwrap();
    assert_eq!(tokens.len(), 2);
    assert_eq!(
        (
            tokens[0].token_id,
            tokens[0].name.as_str(),
            tokens[0].created_at,
            tokens[0].revoked_at
        ),
        (first.token_id, "one", 4, Some(6))
    );
    assert_eq!(
        (tokens[1].token_id, tokens[1].revoked_at),
        (second.token_id, None)
    );
    store.close().await;
    assert!(store.begin_write().await.is_err());
}
both_engines!(auth_lifecycle, auth_lifecycle_sqlite, auth_lifecycle_pg);

async fn adopt_password(store: Arc<dyn StorageAll>) {
    let auth_store: Arc<dyn hippocampus::storage::CloudAuthStore> = store;
    let svc = hippocampus::services::AuthService::new(auth_store).unwrap();
    let first = hippocampus::domain::AdminPassword::parse("first-password-0123456789").unwrap();
    let second = hippocampus::domain::AdminPassword::parse("second-password-987654321").unwrap();
    assert!(svc.adopt(&first).await.unwrap());
    svc.link(first.core(), "a").await.unwrap();
    assert!(!svc.adopt(&first).await.unwrap());
    assert!(svc.adopt(&second).await.unwrap());
    assert!(svc.link(first.core(), "b").await.is_err());
    svc.link(second.core(), "b").await.unwrap();
}
both_engines!(adopt_password, adopt_password_sqlite, adopt_password_pg);

async fn embedding_cache(store: Arc<dyn StorageAll>) {
    let n = node("aaaa", "Glaze", Some("Fired"));
    let d = document("dddd", "Journal entry");
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&n).await.unwrap();
    tx.insert_alias(n.id, "Glazes", "glazes", 1).await.unwrap();
    tx.insert_document(&d).await.unwrap();
    tx.commit().await.unwrap();
    let sources = store.embed_sources().await.unwrap();
    assert_eq!(sources.nodes.len(), 1);
    assert_eq!(sources.nodes[0].id, n.id);
    assert_eq!(sources.nodes[0].aliases, ["Glazes"]);
    assert_eq!(sources.docs.len(), 1);
    assert_eq!(sources.docs[0].id, d.id);
    assert_eq!(sources.docs[0].text_hash, d.text_hash);
    let mut owner = OwnerVectors {
        owner: EmbedOwner::Node,
        id: n.id,
        content_hash: text_hash("first"),
        chunks: vec![ChunkVector {
            start: 0,
            end: 5,
            vector: vec![0.25; 384],
        }],
    };
    owner.chunks[0].vector[0] = -0.0;
    let doc_owner = OwnerVectors {
        id: d.id,
        owner: EmbedOwner::Document,
        ..owner.clone()
    };
    store
        .put_embeddings("v1", &[owner.clone(), doc_owner.clone()])
        .await
        .unwrap();
    let loaded = store.load_embeddings("v1").await.unwrap();
    assert_eq!(loaded, [owner.clone(), doc_owner]);
    assert_eq!(loaded[0].chunks[0].vector[0].to_bits(), (-0.0f32).to_bits());
    owner.content_hash = text_hash("second");
    store.put_embeddings("v2", &[owner.clone()]).await.unwrap();
    let mut invalid = owner.clone();
    invalid.chunks[0].vector.pop();
    assert!(store.put_embeddings("v3", &[invalid]).await.is_err());
    assert_eq!(store.load_embeddings("v2").await.unwrap(), [owner]);
    let mut tx = store.begin_write().await.unwrap();
    tx.delete_document(d.id).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(store.prune_embeddings().await.unwrap(), 0);
    assert!(store.load_embeddings("v1").await.unwrap().is_empty());
    assert_eq!(store.changes_head().await.unwrap(), 0);
}
both_engines!(embedding_cache, embedding_cache_sqlite, embedding_cache_pg);

async fn persona_and_history(store: Arc<dyn StorageAll>) {
    let section = PersonaSection::Identity;
    assert!(store.persona_section(section).await.unwrap().is_none());
    let mut self_node = node("aaaa", "Workshop Owner", Some("Keeps a journal"));
    self_node.node_type = NodeType::Self_;
    let mut term = node("bbbb", "Kiln Watch", Some("Firing log"));
    term.node_type = NodeType::Term;
    let mut tx = store.begin_write().await.unwrap();
    assert!(tx.persona_row(section).await.unwrap().is_none());
    tx.insert_node(&self_node).await.unwrap();
    tx.insert_node(&term).await.unwrap();
    tx.insert_alias(term.id, "Firing Watch", "firing watch", 1)
        .await
        .unwrap();
    let mut base_rev = Hlc::ZERO;
    for (ms, content) in [(1, "first"), (2, "second"), (3, "scrubbed")] {
        let change = record(
            Change::PersonaSet(
                persona_id(section),
                PersonaSet {
                    v: 1,
                    section,
                    content: content.into(),
                    client: "test".into(),
                    base_rev: base_rev.encode(),
                },
            ),
            ms,
        );
        tx.append_applied(&change, ms == 3).await.unwrap();
        if ms != 3 {
            let row = PersonaRow {
                section,
                content: content.into(),
                updated_by: "dev-a".into(),
                rev: change.hlc,
            };
            tx.put_persona(&row).await.unwrap();
            assert_eq!(tx.persona_row(section).await.unwrap(), Some(row));
            base_rev = change.hlc;
        }
    }
    tx.commit().await.unwrap();
    assert_eq!(
        store
            .persona_section(section)
            .await
            .unwrap()
            .unwrap()
            .content,
        "second"
    );
    let brief = store.brief_rows().await.unwrap();
    assert_eq!(brief.persona.len(), 1);
    assert_eq!(brief.self_node.unwrap().node.id, self_node.id);
    assert_eq!(brief.terms[0].aliases, ["Firing Watch"]);
    assert_eq!((brief.nodes, brief.docs), (2, 0));
    let versions = store.persona_versions(section).await.unwrap();
    let values: Vec<_> = versions
        .iter()
        .map(|v| (v.rev.ms, v.content.as_str(), v.base_rev.ms))
        .collect();
    assert_eq!(values, [(2, "second", 1), (1, "first", 0)]);
}
both_engines!(
    persona_and_history,
    persona_and_history_sqlite,
    persona_and_history_pg
);

async fn change_queue_and_cursor(store: Arc<dyn StorageAll>) {
    let first = marker("m:first", 8);
    let second = marker("m:second", 2);
    assert_eq!(store.changes_head().await.unwrap(), 0);
    assert_eq!(store.pull_cursor().await.unwrap(), 0);
    assert!(store.last_hlc().await.unwrap().is_none());
    assert!(!store.has_change(first.change.entity_id()).await.unwrap());
    let mut tx = store.begin_write().await.unwrap();
    tx.append_change(&first).await.unwrap();
    tx.append_change(&second).await.unwrap();
    assert!(tx.change_exists(first.change.entity_id()).await.unwrap());
    assert_eq!(
        tx.scrub_changes(second.change.entity_id()).await.unwrap(),
        1
    );
    tx.set_pull_cursor(41).await.unwrap();
    tx.commit().await.unwrap();

    assert_eq!(store.last_hlc().await.unwrap(), Some(first.hlc));
    assert!(store.has_change(first.change.entity_id()).await.unwrap());
    assert_eq!(store.pull_cursor().await.unwrap(), 41);
    assert_eq!(store.pending_count().await.unwrap(), 2);
    let pending = store.pending_changes(1).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].record, first);
    assert_eq!(store.mark_pushed(pending[0].seq).await.unwrap(), 1);
    assert_eq!(store.mark_pushed(pending[0].seq).await.unwrap(), 0);
    assert_eq!(store.pending_count().await.unwrap(), 1);
    let page = store.changes_after(pending[0].seq, 1).await.unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].record.change_id, second.change_id);
    assert!(matches!(page[0].record.change, Change::Scrubbed(..)));
    let mut seen = Vec::new();
    let mut cursor = 0;
    pull_one(store.as_ref(), &mut cursor, &mut seen).await;
    assert_eq!(seen, [pending[0].seq, page[0].seq]);
    assert_eq!(store.changes_head().await.unwrap(), page[0].seq);
}
both_engines!(
    change_queue_and_cursor,
    change_queue_and_cursor_sqlite,
    change_queue_and_cursor_pg
);

async fn group_merge_and_delete(store: Arc<dyn StorageAll>) {
    let name = "Tile Maker";
    let old = node("aaaa", name, Some("older"));
    let new = node("bbbb", name, Some("newer"));
    let d = document("dddd", "Tiles stacked in a shed");
    let e = edge(old.id, new.id, d.id);
    let logged_edge = record(
        Change::EdgeCreate(
            e.id,
            EdgeCreate {
                v: 1,
                src_id: old.id,
                dst_id: new.id,
                edge_type: EdgeType::new("knows").unwrap(),
                note: None,
                source_doc_id: Some(d.id),
                created_at: 1,
            },
        ),
        2,
    );
    let mut tx = store.begin_write().await.unwrap();
    assert!(!tx.node_exists(old.id).await.unwrap());
    assert!(tx.node_key(old.id).await.unwrap().is_none());
    tx.insert_node(&old).await.unwrap();
    tx.insert_node(&new).await.unwrap();
    assert!(tx.node_exists(old.id).await.unwrap());
    let key = tx.node_key(new.id).await.unwrap().unwrap();
    assert_eq!(key.norm.as_deref(), Some("tile maker"));
    let members = tx.group_members(&key).await.unwrap();
    assert_eq!(members, [old.id, new.id]);
    tx.insert_document(&d).await.unwrap();
    tx.link_node_document(new.id, d.id, 1).await.unwrap();
    tx.put_edge(&e, false).await.unwrap();
    tx.put_edge(&e, true).await.unwrap();
    tx.append_applied(&logged_edge, false).await.unwrap();
    let origin = tx.edge_origin(e.id).await.unwrap().unwrap();
    assert_eq!(
        (origin.src, origin.dst, origin.edge_type.as_str()),
        (old.id, new.id, "knows")
    );
    assert_eq!(tx.group_changes(&members).await.unwrap(), [logged_edge]);
    tx.upsert_alias(old.id, "Zeta", "alias", 1).await.unwrap();
    tx.upsert_alias(old.id, "Alpha", "alias", 2).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        store.fts_nodes(&["alpha".into()], 10).await.unwrap(),
        [old.id]
    );
    assert!(
        store
            .fts_nodes(&["zeta".into()], 10)
            .await
            .unwrap()
            .is_empty()
    );

    let mut tx = store.begin_write().await.unwrap();
    tx.clear_group_state(&members).await.unwrap();
    assert_eq!(tx.edge_note(e.id).await.unwrap(), None);
    assert!(tx.alias_norms(old.id).await.unwrap().is_empty());
    assert_eq!(tx.node_summary(old.id).await.unwrap(), None);
    tx.set_survivor(old.id, &members, 3).await.unwrap();
    assert_eq!(tx.resolve_node(new.id).await.unwrap(), old.id);
    assert_eq!(tx.nodes_by_prefix("bbbb").await.unwrap()[0].id, old.id);
    assert!(!tx.is_tombstoned(old.id).await.unwrap());
    tx.add_tombstone(old.id).await.unwrap();
    tx.add_tombstone(old.id).await.unwrap();
    assert!(tx.is_tombstoned(old.id).await.unwrap());
    tx.commit().await.unwrap();
    assert_eq!(store.nodes_by_prefix("bbbb").await.unwrap()[0].id, old.id);
    assert!(store.node_card(new.id).await.unwrap().is_none());
    assert!(store.document_nodes(d.id).await.unwrap().is_empty());

    let mut tx = store.begin_write().await.unwrap();
    tx.delete_node(old.id).await.unwrap();
    tx.delete_document(d.id).await.unwrap();
    assert_eq!(tx.resolve_node(new.id).await.unwrap(), new.id);
    tx.commit().await.unwrap();
    assert!(
        store
            .fts_nodes(&["maker".into()], 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .fts_documents(&["tiles".into()], 10)
            .await
            .unwrap()
            .is_empty()
    );
}
both_engines!(
    group_merge_and_delete,
    group_merge_and_delete_sqlite,
    group_merge_and_delete_pg
);

async fn thread_statement_set_read_and_cleared(store: Arc<dyn StorageAll>) {
    let mut thread = node("aaaa", "Garden Gate", None);
    thread.node_type = NodeType::OpenThread;
    let id = thread.id;
    let stated = ThreadStatement {
        status: ThreadStatus::Closed,
        at_ms: 1_765_000_000_123,
    };
    let stamp = Stamp {
        hlc: Hlc { ms: 5, counter: 0 },
        device_id: "dev-a".into(),
    };
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&thread).await.unwrap();
    assert_eq!(tx.thread_statement(id).await.unwrap(), None);
    tx.set_thread_statement(id, stated).await.unwrap();
    assert_eq!(tx.thread_statement(id).await.unwrap(), Some(stated));
    assert!(
        tx.claim(id, StampField::Status, &stamp, StampRule::Later)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    let card = store.node_card(id).await.unwrap().unwrap();
    assert_eq!(card.statement, Some(stated));

    let mut tx = store.begin_write().await.unwrap();
    tx.clear_group_state(&[id]).await.unwrap();
    assert_eq!(tx.thread_statement(id).await.unwrap(), None);
    // The stamp is gone too, so the same statement can be claimed again.
    assert!(
        tx.claim(id, StampField::Status, &stamp, StampRule::Later)
            .await
            .unwrap()
    );
}
both_engines!(
    thread_statement_set_read_and_cleared,
    thread_statement_set_read_and_cleared_sqlite,
    thread_statement_set_read_and_cleared_pg
);

fn thread(key: &str, name: &str) -> NewNode {
    let mut n = node(key, name, Some("Sticks."));
    n.node_type = NodeType::OpenThread;
    n
}

async fn brief_lists_open_threads(store: Arc<dyn StorageAll>) {
    let never = thread("aaaa", "Never Stated");
    let reopened = thread("bbbb", "Reopened");
    let closed = thread("cccc", "Closed");
    let deleted = thread("dddd", "Deleted");
    let person = node("eeee", "Bea Soto", None);
    let mut kept = document("ffff", "Invented entry");
    kept.occurred_at = Some("2026-09".into());
    let gone = document("gggg", "Another invented entry");
    let mut tx = store.begin_write().await.unwrap();
    for n in [&never, &reopened, &closed, &deleted, &person] {
        tx.insert_node(n).await.unwrap();
    }
    for d in [&kept, &gone] {
        tx.insert_document(d).await.unwrap();
        tx.link_node_document(never.id, d.id, 1).await.unwrap();
    }
    for (id, status) in [
        (reopened.id, ThreadStatus::Open),
        (closed.id, ThreadStatus::Closed),
    ] {
        let statement = ThreadStatement { status, at_ms: 7 };
        tx.set_thread_statement(id, statement).await.unwrap();
    }
    tx.delete_node(deleted.id).await.unwrap();
    tx.delete_document(gone.id).await.unwrap();
    tx.commit().await.unwrap();

    let mut threads = store.brief_rows().await.unwrap().threads;
    threads.sort_by(|a, b| a.node.name.cmp(&b.node.name));
    let names: Vec<_> = threads.iter().map(|t| t.node.name.as_str()).collect();
    assert_eq!(names, ["Never Stated", "Reopened"]);
    let first = &threads[0];
    assert_eq!(first.summary.as_deref(), Some("Sticks."));
    assert_eq!((first.created_at, first.statement), (never.at_ms, None));
    assert_eq!(first.docs.len(), 1);
    assert_eq!(first.docs[0].occurred_at.as_deref(), Some("2026-09"));
    assert_eq!(first.docs[0].created_at, kept.at_ms);
    assert_eq!(
        threads[1].statement.map(|s| (s.status, s.at_ms)),
        Some((ThreadStatus::Open, 7))
    );
}
both_engines!(
    brief_lists_open_threads,
    brief_lists_open_threads_sqlite,
    brief_lists_open_threads_pg
);

async fn linked_thread(store: &dyn StorageAll) {
    let t = thread("aaaa", "Garden Gate");
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&t).await.unwrap();
    tx.insert_node(&thread("dddd", "Removed Thread"))
        .await
        .unwrap();
    for d in [
        document("bbbb", "Unlinked entry"),
        document("cccc", "Removed entry"),
    ] {
        tx.insert_document(&d).await.unwrap();
        tx.link_node_document(t.id, d.id, 1).await.unwrap();
    }
    tx.commit().await.unwrap();
}

const SOFT_DELETES: [&str; 3] = [
    "UPDATE nodes SET deleted_at = 1 WHERE handle = 'dddd'",
    "UPDATE node_documents SET deleted_at = 1 \
     WHERE document_id = (SELECT id FROM documents WHERE handle = 'bbbb')",
    "UPDATE documents SET deleted_at = 1 WHERE handle = 'cccc'",
];

async fn assert_no_doc_dates(store: &dyn StorageAll) {
    let threads = store.brief_rows().await.unwrap().threads;
    assert_eq!(threads.len(), 1);
    assert!(threads[0].docs.is_empty(), "{:?}", threads[0].docs);
}

#[tokio::test]
async fn brief_skips_soft_deleted_dates_sqlite() {
    use common::engines::SqliteEngine;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
    let engine = SqliteEngine(tempfile::tempdir().unwrap());
    let store = engine.open_cloud().await;
    linked_thread(store.as_ref()).await;
    let options = SqliteConnectOptions::new().filename(engine.0.path().join("cloud.db"));
    let pool = SqlitePool::connect_with(options).await.unwrap();
    for sql in SOFT_DELETES {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    assert_no_doc_dates(store.as_ref()).await;
}

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn brief_skips_soft_deleted_dates_pg() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let store = engine.open_cloud().await;
    linked_thread(store.as_ref()).await;
    let pool = sqlx::PgPool::connect_with(engine.options()).await.unwrap();
    for sql in SOFT_DELETES {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    assert_no_doc_dates(store.as_ref()).await;
}

/// The migrations of the previous release, copied so that checksums match.
fn migrations_up_to_0010(engine: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage")
        .join(engine)
        .join("migrations");
    for entry in std::fs::read_dir(src).unwrap() {
        let name = entry.unwrap();
        if name.file_name().to_str().unwrap() < "0011" {
            std::fs::copy(name.path(), dir.path().join(name.file_name())).unwrap();
        }
    }
    dir
}

async fn assert_upgraded_thread(store: &dyn Storage, id: Uuid) {
    let card = store.node_card(id).await.unwrap().unwrap();
    assert_eq!(card.node.name, "Garden Gate");
    assert_eq!(card.node.node_type, NodeType::OpenThread);
    assert_eq!(card.summary.as_deref(), Some("Sticks."));
    assert_eq!(card.statement, None);
}

const OLD_THREAD: &str = "'aaaa', 'OpenThread', 'Garden Gate', 'garden gate', 'Sticks.', 1, 1";

#[tokio::test]
async fn upgrade_from_10_keeps_threads_open_sqlite() {
    use hippocampus::storage::sqlite::{Role, SqliteStorage};
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cloud.db");
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true);
    let pool = SqlitePool::connect_with(options).await.unwrap();
    let old = migrations_up_to_0010("sqlite");
    let migrator = sqlx::migrate::Migrator::new(old.path()).await.unwrap();
    migrator.run(&pool).await.unwrap();
    let id = Uuid::now_v7();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO nodes (id, handle, type, name, name_norm, summary, created_at, updated_at) \
         VALUES (?1, {OLD_THREAD})"
    )))
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    let store = SqliteStorage::open_with(&path, Role::Cloud).await.unwrap();
    assert_upgraded_thread(&store, id).await;
}

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn upgrade_from_10_keeps_threads_open_pg() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let pool = sqlx::PgPool::connect_with(engine.options()).await.unwrap();
    let old = migrations_up_to_0010("postgres");
    let migrator = sqlx::migrate::Migrator::new(old.path()).await.unwrap();
    migrator.run(&pool).await.unwrap();
    let id = Uuid::now_v7();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO nodes (id, handle, type, name, name_norm, summary, created_at, updated_at) \
         VALUES ($1, {OLD_THREAD})"
    )))
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;
    let store = engine.open_cloud().await;
    assert_upgraded_thread(store.as_ref(), id).await;
}

async fn stamp_order(store: Arc<dyn StorageAll>) {
    let id = Uuid::now_v7();
    let mut tx = store.begin_write().await.unwrap();
    for (field, rule, steps) in [
        (
            StampField::Summary,
            StampRule::Later,
            [
                (3, "A", true),
                (3, "a", true),
                (2, "z", false),
                (4, "A", true),
            ],
        ),
        (
            StampField::Create,
            StampRule::Earlier,
            [
                (3, "a", true),
                (3, "A", true),
                (4, "A", false),
                (2, "z", true),
            ],
        ),
    ] {
        for (ms, device_id, wins) in steps {
            let stamp = Stamp {
                hlc: Hlc { ms, counter: 0 },
                device_id: device_id.into(),
            };
            assert_eq!(tx.claim(id, field, &stamp, rule).await.unwrap(), wins);
            assert!(!tx.claim(id, field, &stamp, rule).await.unwrap());
        }
    }
    tx.commit().await.unwrap();
}
both_engines!(stamp_order, stamp_order_sqlite, stamp_order_pg);

async fn archive_upserts_and_rollback(store: Arc<dyn StorageAll>) {
    let n = node("aaaa", "Kiln", None);
    let d = document("dddd", "Draft text");
    let blob = NewBlob {
        sha256: text_hash("invented image bytes"),
        mime: "image/png".into(),
        size: 12,
        at_ms: 1,
    };
    let original = NewOriginal {
        entity_id: n.id,
        entity: OriginalEntity::Node,
        field: OriginalField::Name,
        lang: LangTag::new("es").unwrap(),
        text: "Horno".into(),
        at_ms: 1,
    };
    let attachment = NewAttachment {
        owner_id: n.id,
        owner: AttachmentOwner::Node,
        blob_sha256: blob.sha256.clone(),
        caption: None,
        at_ms: 1,
    };
    let conversation = NewConversation {
        id: Uuid::now_v7(),
        client: "test".into(),
        external_id: "s-1".into(),
        title: "Firing log".into(),
        text: "Invented transcript".into(),
        project: None,
        started_at: Some(1),
        ended_at: None,
        msg_count: Some(1),
        raw_sha256: Some(blob.sha256.clone()),
        at_ms: 1,
    };
    let mut tx = store.begin_write().await.unwrap();
    assert_eq!(tx.table_counts().await.unwrap(), TableCounts::default());
    tx.insert_node(&n).await.unwrap();
    tx.insert_blob(&blob).await.unwrap();
    tx.insert_original(&original).await.unwrap();
    tx.insert_attachment(&attachment).await.unwrap();
    tx.insert_conversation(&conversation).await.unwrap();
    tx.put_document(&d).await.unwrap();
    let updated = NewDocument {
        text: "Ignored replacement".into(),
        occurred_at: Some("2025-02-03".into()),
        ..d.clone()
    };
    tx.put_document(&updated).await.unwrap();
    tx.put_blob(&NewBlob {
        size: 45,
        ..blob.clone()
    })
    .await
    .unwrap();
    tx.put_original(&NewOriginal {
        text: "Horno cerámico".into(),
        ..original
    })
    .await
    .unwrap();
    tx.upsert_attachment(&NewAttachment {
        caption: Some("Caption".into()),
        ..attachment
    })
    .await
    .unwrap();
    tx.put_conversation(&NewConversation {
        msg_count: Some(2),
        ..conversation
    })
    .await
    .unwrap();
    let expected = TableCounts {
        nodes: 1,
        documents: 1,
        originals: 1,
        conversations: 1,
        blobs: 1,
        attachments: 1,
        ..TableCounts::default()
    };
    assert_eq!(tx.table_counts().await.unwrap(), expected);
    assert_eq!(store.blob_size(&blob.sha256).await.unwrap(), None);
    tx.commit().await.unwrap();

    assert_eq!(store.blob_size(&blob.sha256).await.unwrap(), Some(45));
    assert_eq!(store.blob_hashes().await.unwrap(), [(blob.sha256, 45)]);
    let updated = store.document(d.id).await.unwrap().unwrap();
    assert_eq!(updated.text, d.text);
    assert_eq!(updated.doc.date_label, "2025-02-03");
    let mut tx = store.begin_write().await.unwrap();
    tx.delete_node(n.id).await.unwrap();
    tx.delete_document(d.id).await.unwrap();
    let after_delete = TableCounts {
        blobs: 1,
        conversations: 1,
        ..TableCounts::default()
    };
    assert_eq!(tx.table_counts().await.unwrap(), after_delete);
    drop(tx);
    let mut tx = store.begin_write().await.unwrap();
    assert_eq!(tx.table_counts().await.unwrap(), expected);
    assert_eq!(store.commit_generation(), 1);
    tx.commit().await.unwrap();
}
both_engines!(
    archive_upserts_and_rollback,
    archive_upserts_and_rollback_sqlite,
    archive_upserts_and_rollback_pg
);

async fn fts_folds_accents(store: Arc<dyn StorageAll>) {
    let n = node("aaaa", "Café Lúmina", None);
    let d = document("dddd", "Kayak shop in Ñuñoa");
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&n).await.unwrap();
    tx.insert_document(&d).await.unwrap();
    tx.commit().await.unwrap();
    for term in ["cafe", "CAFÉ"] {
        assert_eq!(store.fts_nodes(&[term.into()], 10).await.unwrap(), [n.id]);
    }
    for term in ["nunoa", "Ñuñoa"] {
        assert_eq!(
            store.fts_documents(&[term.into()], 10).await.unwrap(),
            [d.id]
        );
    }
}
both_engines!(
    fts_folds_accents,
    fts_folds_accents_sqlite,
    fts_folds_accents_pg
);

async fn insert_docs(store: &Arc<dyn StorageAll>, texts: &[&str]) -> Vec<Uuid> {
    let mut tx = store.begin_write().await.unwrap();
    let mut ids = Vec::new();
    for (i, text) in texts.iter().enumerate() {
        let d = document(&format!("d{i:03}"), text);
        tx.insert_document(&d).await.unwrap();
        ids.push(d.id);
    }
    tx.commit().await.unwrap();
    ids
}

async fn fts_doc_rare_term_outranks_common(store: Arc<dyn StorageAll>) {
    let ids = insert_docs(
        &store,
        &[
            "common bowl",
            "common plate",
            "common cup",
            "common jar",
            "common vase",
            "zephyr bowl",
        ],
    )
    .await;
    let hits = store
        .fts_documents(&["common".into(), "zephyr".into()], 10)
        .await
        .unwrap();
    assert_eq!(hits.len(), 6);
    assert_eq!(hits[0], ids[5]);
}
both_engines!(
    fts_doc_rare_term_outranks_common,
    fts_doc_rare_term_outranks_common_sqlite,
    fts_doc_rare_term_outranks_common_pg
);

async fn fts_doc_length_norm(store: Arc<dyn StorageAll>) {
    let long = format!("kiln {}", "slip ".repeat(30));
    let ids = insert_docs(
        &store,
        &[
            &long,
            "kiln glaze",
            "wheel clay",
            "bowl plate",
            "cup jar",
            "vase tile",
        ],
    )
    .await;
    let hits = store.fts_documents(&["kiln".into()], 10).await.unwrap();
    assert_eq!(hits, [ids[1], ids[0]]);
}
both_engines!(
    fts_doc_length_norm,
    fts_doc_length_norm_sqlite,
    fts_doc_length_norm_pg
);

async fn fts_doc_empty_and_phrase_terms(store: Arc<dyn StorageAll>) {
    let ids = insert_docs(
        &store,
        &[
            "amber glaze amber glaze on clay",
            "glaze amber only",
            "plain tile",
            "plain cup",
            "plain jar",
        ],
    )
    .await;
    assert!(store.fts_documents(&[], 10).await.unwrap().is_empty());
    assert!(
        store
            .fts_documents(&["!!!".into()], 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .fts_documents(&["amber glaze".into()], 10)
            .await
            .unwrap(),
        [ids[0]]
    );
}
both_engines!(
    fts_doc_empty_and_phrase_terms,
    fts_doc_empty_and_phrase_terms_sqlite,
    fts_doc_empty_and_phrase_terms_pg
);

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn pg_fts_no_stemming() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let store = engine.open_cloud().await;
    let n = node("aaaa", "Running", None);
    let d = document("dddd", "running");
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&n).await.unwrap();
    tx.insert_document(&d).await.unwrap();
    tx.commit().await.unwrap();
    assert!(
        store
            .fts_nodes(&["run".into()], 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .fts_documents(&["run".into()], 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store.fts_nodes(&["running".into()], 10).await.unwrap(),
        [n.id]
    );
    assert_eq!(
        store.fts_documents(&["running".into()], 10).await.unwrap(),
        [d.id]
    );
}

async fn append_applied_idempotent(store: Arc<dyn StorageAll>) {
    let record = marker("m:one", 15);
    let mut tx = store.begin_write().await.unwrap();
    assert!(tx.append_applied(&record, false).await.unwrap());
    assert!(!tx.append_applied(&record, false).await.unwrap());
    tx.commit().await.unwrap();
    let log = store.changes_after(0, 10).await.unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(store.changes_head().await.unwrap(), log[0].seq);
    assert_eq!(store.pending_count().await.unwrap(), 0);
}
both_engines!(
    append_applied_idempotent,
    append_applied_idempotent_sqlite,
    append_applied_idempotent_pg
);

async fn pull_one(store: &dyn Storage, cursor: &mut i64, seen: &mut Vec<i64>) {
    let head = store.changes_head().await.unwrap();
    while let Some(row) = store.changes_after(*cursor, 1).await.unwrap().first() {
        *cursor = row.seq;
        seen.push(row.seq);
    }
    assert!(
        *cursor >= head,
        "head {head} exceeds last visible seq {cursor}"
    );
}

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn pg_seq_visibility_monotonic() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let store = engine.open_cloud().await;
    let mut first = store.begin_write().await.unwrap();
    first.append_change(&marker("m:first", 20)).await.unwrap();
    let writer = store.clone();
    let (started, ready) = tokio::sync::oneshot::channel();
    let mut second = tokio::spawn(async move {
        started.send(()).unwrap();
        let mut tx = writer.begin_write().await.unwrap();
        tx.append_change(&marker("m:second", 21)).await.unwrap();
        tx.commit().await.unwrap();
    });
    ready.await.unwrap();
    let mut cursor = 0;
    let mut seen = Vec::new();
    let completed_early = tokio::time::timeout(Duration::from_millis(500), &mut second).await;
    tokio::time::timeout(
        Duration::from_secs(5),
        pull_one(store.as_ref(), &mut cursor, &mut seen),
    )
    .await
    .expect("pull must not wait for the write lock");
    first.commit().await.unwrap();
    match completed_early {
        Ok(result) => result.unwrap(),
        Err(_) => tokio::time::timeout(Duration::from_secs(5), second)
            .await
            .unwrap()
            .unwrap(),
    }
    pull_one(store.as_ref(), &mut cursor, &mut seen).await;
    assert_eq!(seen, [1, 2], "cursor skipped a committed change");
}

fn edge_create(id: Uuid, src: Uuid, dst: Uuid, ms: u64) -> ChangeRecord {
    record(
        Change::EdgeCreate(
            id,
            EdgeCreate {
                v: 1,
                src_id: src,
                dst_id: dst,
                edge_type: EdgeType::new("knows").unwrap(),
                note: Some("invented note".into()),
                source_doc_id: None,
                created_at: 1,
            },
        ),
        ms,
    )
}

fn attachment_add(owner: Uuid, sha: &str, ms: u64) -> ChangeRecord {
    record(
        Change::AttachmentAdd(
            owner,
            AttachmentAdd {
                v: 1,
                owner: AttachmentOwner::Node,
                blob_sha256: sha.into(),
                caption: None,
                created_at: 1,
            },
        ),
        ms,
    )
}

fn redact(id: Uuid, target: RedactTarget, ms: u64) -> ChangeRecord {
    record(Change::Redact(id, Redact { v: 1, target }), ms)
}

async fn incident_edges_from_log(store: Arc<dyn StorageAll>) {
    let (a, b, c) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let (ab, ca, bc) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let mut tx = store.begin_write().await.unwrap();
    tx.append_change(&edge_create(ab, a, b, 1)).await.unwrap();
    tx.append_change(&edge_create(ca, c, a, 2)).await.unwrap();
    tx.append_change(&edge_create(bc, b, c, 3)).await.unwrap();
    let mut got = tx.incident_edges(a).await.unwrap();
    got.sort();
    let mut want = vec![ab, ca];
    want.sort();
    assert_eq!(got, want);
    tx.scrub_changes(ab).await.unwrap();
    assert_eq!(tx.incident_edges(a).await.unwrap(), [ca]);
    assert!(tx.incident_edges(Uuid::now_v7()).await.unwrap().is_empty());
    tx.commit().await.unwrap();
}
both_engines!(
    incident_edges_from_log,
    incident_edges_from_log_sqlite,
    incident_edges_from_log_pg
);

async fn attachment_blobs_from_log(store: Arc<dyn StorageAll>) {
    let (a, b) = (Uuid::now_v7(), Uuid::now_v7());
    let (s1, s2) = (text_hash("invented one"), text_hash("invented two"));
    let mut tx = store.begin_write().await.unwrap();
    tx.append_change(&attachment_add(a, &s1, 1)).await.unwrap();
    tx.append_change(&attachment_add(a, &s2, 2)).await.unwrap();
    tx.append_change(&attachment_add(a, &s1, 3)).await.unwrap();
    tx.append_change(&attachment_add(b, &s1, 4)).await.unwrap();
    let mut got = tx.attachment_blobs(a).await.unwrap();
    got.sort();
    let mut want = vec![s1.clone(), s2];
    want.sort();
    assert_eq!(got, want);
    assert_eq!(tx.attachment_blobs(b).await.unwrap(), [s1]);
    tx.scrub_changes(b).await.unwrap();
    assert!(tx.attachment_blobs(b).await.unwrap().is_empty());
    tx.commit().await.unwrap();
}
both_engines!(
    attachment_blobs_from_log,
    attachment_blobs_from_log_sqlite,
    attachment_blobs_from_log_pg
);

fn blob(text: &str) -> NewBlob {
    NewBlob {
        sha256: text_hash(text),
        mime: "image/png".into(),
        size: 4,
        at_ms: 1,
    }
}

async fn kill_blob_clears_every_owner(store: Arc<dyn StorageAll>) {
    let (n1, n2) = (node("aaaa", "Kiln", None), node("bbbb", "Glaze", None));
    let (keep, gone) = (blob("invented keep"), blob("invented gone"));
    let conv = NewConversation {
        id: Uuid::now_v7(),
        client: "test".into(),
        external_id: "s-1".into(),
        title: "Firing log".into(),
        text: "Invented transcript".into(),
        project: None,
        started_at: None,
        ended_at: None,
        msg_count: None,
        raw_sha256: Some(gone.sha256.clone()),
        at_ms: 1,
    };
    let stamp = Stamp {
        hlc: Hlc { ms: 1, counter: 0 },
        device_id: "dev-a".into(),
    };
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&n1).await.unwrap();
    tx.insert_node(&n2).await.unwrap();
    for b in [&keep, &gone] {
        tx.insert_blob(b).await.unwrap();
        tx.claim(
            blob_id(&b.sha256),
            StampField::Create,
            &stamp,
            StampRule::Earlier,
        )
        .await
        .unwrap();
    }
    for owner in [n1.id, n2.id] {
        for b in [&keep, &gone] {
            tx.insert_attachment(&NewAttachment {
                owner_id: owner,
                owner: AttachmentOwner::Node,
                blob_sha256: b.sha256.clone(),
                caption: None,
                at_ms: 1,
            })
            .await
            .unwrap();
        }
    }
    tx.insert_conversation(&conv).await.unwrap();
    tx.kill_blob(&gone.sha256).await.unwrap();
    let counts = tx.table_counts().await.unwrap();
    assert_eq!((counts.blobs, counts.attachments), (1, 2));
    assert!(
        tx.claim(
            blob_id(&gone.sha256),
            StampField::Create,
            &stamp,
            StampRule::Earlier
        )
        .await
        .unwrap()
    );
    tx.commit().await.unwrap();
    assert_eq!(store.blob_size(&gone.sha256).await.unwrap(), None);
    assert!(store.blob_size(&keep.sha256).await.unwrap().is_some());
}
both_engines!(
    kill_blob_clears_every_owner,
    kill_blob_clears_every_owner_sqlite,
    kill_blob_clears_every_owner_pg
);

async fn purge_flag_cycle(store: Arc<dyn StorageAll>) {
    assert!(!store.purge_pending().await.unwrap());
    assert_eq!(store.purge_disk().await.unwrap(), Purge::Clean);
    let mut tx = store.begin_write().await.unwrap();
    tx.request_purge().await.unwrap();
    tx.request_purge().await.unwrap();
    tx.commit().await.unwrap();
    assert!(store.purge_pending().await.unwrap());
    assert_eq!(store.purge_disk().await.unwrap(), Purge::Done);
    assert!(!store.purge_pending().await.unwrap());
    assert_eq!(store.purge_disk().await.unwrap(), Purge::Clean);
}
both_engines!(
    purge_flag_cycle,
    purge_flag_cycle_sqlite,
    purge_flag_cycle_pg
);

async fn redacted_ids_by_target(store: Arc<dyn StorageAll>) {
    let (n, d) = (Uuid::now_v7(), Uuid::now_v7());
    assert!(
        store
            .redacted_ids(RedactTarget::Node)
            .await
            .unwrap()
            .is_empty()
    );
    let mut tx = store.begin_write().await.unwrap();
    tx.append_change(&redact(n, RedactTarget::Node, 1))
        .await
        .unwrap();
    tx.append_change(&redact(d, RedactTarget::Document, 2))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(store.redacted_ids(RedactTarget::Node).await.unwrap(), [n]);
    assert_eq!(
        store.redacted_ids(RedactTarget::Document).await.unwrap(),
        [d]
    );
}
both_engines!(
    redacted_ids_by_target,
    redacted_ids_by_target_sqlite,
    redacted_ids_by_target_pg
);

async fn tombstoned_returns_subset(store: Arc<dyn StorageAll>) {
    let (a, b, c) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    assert!(store.tombstoned(&[a, b]).await.unwrap().is_empty());
    assert!(store.tombstoned(&[]).await.unwrap().is_empty());
    let mut tx = store.begin_write().await.unwrap();
    tx.add_tombstone(a).await.unwrap();
    tx.add_tombstone(c).await.unwrap();
    tx.commit().await.unwrap();
    let mut got = store.tombstoned(&[a, b, c]).await.unwrap();
    got.sort();
    let mut want = vec![a, c];
    want.sort();
    assert_eq!(got, want);
}
both_engines!(
    tombstoned_returns_subset,
    tombstoned_returns_subset_sqlite,
    tombstoned_returns_subset_pg
);

fn vectors(owner: EmbedOwner, id: Uuid) -> OwnerVectors {
    OwnerVectors {
        owner,
        id,
        content_hash: text_hash("invented content"),
        chunks: vec![ChunkVector {
            start: 0,
            end: 5,
            vector: vec![0.5; 384],
        }],
    }
}

async fn delete_node_drops_embeddings(store: Arc<dyn StorageAll>) {
    let n = node("aaaa", "Glaze", None);
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&n).await.unwrap();
    tx.commit().await.unwrap();
    let owner = vectors(EmbedOwner::Node, n.id);
    store.put_embeddings("v1", &[owner]).await.unwrap();
    assert_eq!(store.load_embeddings("v1").await.unwrap().len(), 1);
    let mut tx = store.begin_write().await.unwrap();
    tx.delete_node(n.id).await.unwrap();
    tx.commit().await.unwrap();
    assert!(store.load_embeddings("v1").await.unwrap().is_empty());
}
both_engines!(
    delete_node_drops_embeddings,
    delete_node_drops_embeddings_sqlite,
    delete_node_drops_embeddings_pg
);

async fn delete_document_drops_embeddings(store: Arc<dyn StorageAll>) {
    let d = document("dddd", "Journal entry");
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_document(&d).await.unwrap();
    tx.commit().await.unwrap();
    store
        .put_embeddings("v1", &[vectors(EmbedOwner::Document, d.id)])
        .await
        .unwrap();
    assert_eq!(store.load_embeddings("v1").await.unwrap().len(), 1);
    let mut tx = store.begin_write().await.unwrap();
    tx.delete_document(d.id).await.unwrap();
    tx.commit().await.unwrap();
    assert!(store.load_embeddings("v1").await.unwrap().is_empty());
}
both_engines!(
    delete_document_drops_embeddings,
    delete_document_drops_embeddings_sqlite,
    delete_document_drops_embeddings_pg
);

async fn put_embeddings_skips_absent_owner(store: Arc<dyn StorageAll>) {
    let (n, d) = (node("aaaa", "Glaze", None), document("dddd", "Journal"));
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&n).await.unwrap();
    tx.insert_document(&d).await.unwrap();
    tx.commit().await.unwrap();
    let mut tx = store.begin_write().await.unwrap();
    tx.delete_node(n.id).await.unwrap();
    tx.delete_document(d.id).await.unwrap();
    tx.commit().await.unwrap();
    let ghost = vectors(EmbedOwner::Node, Uuid::now_v7());
    let batch = [
        vectors(EmbedOwner::Node, n.id),
        vectors(EmbedOwner::Document, d.id),
        ghost,
    ];
    store.put_embeddings("v1", &batch).await.unwrap();
    assert!(store.load_embeddings("v1").await.unwrap().is_empty());
}
both_engines!(
    put_embeddings_skips_absent_owner,
    put_embeddings_skips_absent_owner_sqlite,
    put_embeddings_skips_absent_owner_pg
);

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn purge_pg_runs_outside_tx() {
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let store = engine.open_cloud().await;
    let (keep, gone) = (
        node("aaaa", "Keeper", Some("Glaze")),
        node("bbbb", "Gone", None),
    );
    let d = document("dddd", "Journal entry");
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&keep).await.unwrap();
    tx.insert_node(&gone).await.unwrap();
    tx.insert_document(&d).await.unwrap();
    tx.delete_node(gone.id).await.unwrap();
    tx.request_purge().await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(store.purge_disk().await.unwrap(), Purge::Done);
    assert!(!store.purge_pending().await.unwrap());
    let mut tx = store.begin_write().await.unwrap();
    let counts = tx.table_counts().await.unwrap();
    assert_eq!((counts.nodes, counts.documents), (1, 1));
    assert_eq!(
        store.fts_nodes(&["glaze".into()], 10).await.unwrap(),
        [keep.id]
    );
    drop(tx);
}

async fn merge_links_skip_scrubbed(store: Arc<dyn StorageAll>) {
    let (live, scrubbed, survivor) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    let merge = |loser| {
        record(
            Change::NodeMerge(
                loser,
                NodeMerge {
                    v: 1,
                    survivor_id: survivor,
                },
            ),
            5,
        )
    };
    let mut tx = store.begin_write().await.unwrap();
    tx.append_change(&merge(live)).await.unwrap();
    tx.append_change(&merge(scrubbed)).await.unwrap();
    tx.scrub_changes(scrubbed).await.unwrap();
    assert_eq!(tx.merge_links().await.unwrap(), [(live, survivor)]);
}
both_engines!(
    merge_links_skip_scrubbed,
    merge_links_skip_scrubbed_sqlite,
    merge_links_skip_scrubbed_pg
);

async fn member_rows_oldest_first_and_skip_missing(store: Arc<dyn StorageAll>) {
    let mut young = node("aaaa", "Pottery", None);
    let mut old = node("bbbb", "Ceramics", None);
    young.at_ms = 2_000;
    old.at_ms = 1_000;
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_node(&young).await.unwrap();
    tx.insert_node(&old).await.unwrap();
    let ids = [young.id, Uuid::now_v7(), old.id];
    let rows = tx.member_rows(&ids).await.unwrap();
    let got: Vec<_> = rows.iter().map(|r| (r.id, r.name.as_str())).collect();
    assert_eq!(got, [(old.id, "Ceramics"), (young.id, "Pottery")]);
    assert!(tx.member_rows(&[]).await.unwrap().is_empty());
}
both_engines!(
    member_rows_oldest_first_and_skip_missing,
    member_rows_oldest_first_and_skip_missing_sqlite,
    member_rows_oldest_first_and_skip_missing_pg
);

async fn quick_check_ok(store: Arc<dyn StorageAll>) {
    assert!(store.quick_check().await.unwrap());
}
both_engines!(quick_check_ok, quick_check_ok_sqlite, quick_check_ok_pg);

fn conv(external_id: &str) -> NewConversation {
    NewConversation {
        id: Uuid::now_v7(),
        client: "claude-code".into(),
        external_id: external_id.into(),
        title: "Invented session".into(),
        text: "Invented transcript".into(),
        project: None,
        started_at: Some(5),
        ended_at: None,
        msg_count: Some(2),
        raw_sha256: None,
        at_ms: 1,
    }
}

fn conv_set(id: Uuid, sha: Option<&str>, ms: u64) -> ChangeRecord {
    record(
        Change::ConversationSet(
            id,
            ConversationSet {
                v: 1,
                client: "claude-code".into(),
                external_id: "s".into(),
                title: "Invented".into(),
                text: "Invented".into(),
                project: None,
                started_at: None,
                ended_at: None,
                msg_count: None,
                raw_sha256: sha.map(str::to_owned),
                created_at: 1,
            },
        ),
        ms,
    )
}

async fn conversations_by_external_prefix_literal(store: Arc<dyn StorageAll>) {
    let mut tx = store.begin_write().await.unwrap();
    for ext in [
        "a_%z-1", "a_%z-2", "axyz-3", "0123-a", "0123-b", "0123-c", "0123-d", "0123-e", "0123-f",
        "01",
    ] {
        tx.insert_conversation(&conv(ext)).await.unwrap();
    }
    tx.commit().await.unwrap();
    let ids = |v: Vec<hippocampus::storage::ConversationRef>| {
        v.into_iter().map(|c| c.external_id).collect::<Vec<_>>()
    };
    assert_eq!(
        ids(store.conversations_by_external_prefix("a_%").await.unwrap()),
        ["a_%z-1", "a_%z-2"]
    );
    assert_eq!(
        ids(store
            .conversations_by_external_prefix("axyz-3")
            .await
            .unwrap()),
        ["axyz-3"]
    );
    let got = store
        .conversations_by_external_prefix("0123")
        .await
        .unwrap();
    assert_eq!(got.len(), 6);
    assert!(got.iter().all(|c| c.external_id.starts_with("0123")));
    assert_eq!(got[0].client, "claude-code");
    assert_eq!(got[0].started_at, Some(5));
    assert_eq!(got[0].msg_count, Some(2));
    assert!(
        store
            .conversations_by_external_prefix("zzz")
            .await
            .unwrap()
            .is_empty()
    );
}
both_engines!(
    conversations_by_external_prefix_literal,
    conversations_by_external_prefix_literal_sqlite,
    conversations_by_external_prefix_literal_pg
);

async fn conversation_blobs_skip_null_and_scrubbed(store: Arc<dyn StorageAll>) {
    let (id, other) = (Uuid::now_v7(), Uuid::now_v7());
    let mut tx = store.begin_write().await.unwrap();
    tx.append_change(&conv_set(id, Some("aa"), 1))
        .await
        .unwrap();
    tx.append_change(&conv_set(id, None, 2)).await.unwrap();
    let scrubbed = Change::from_parts("conversation", "set", id, "null").unwrap();
    tx.append_change(&record(scrubbed, 3)).await.unwrap();
    tx.append_change(&conv_set(id, Some("bb"), 4))
        .await
        .unwrap();
    tx.append_change(&conv_set(id, Some("aa"), 5))
        .await
        .unwrap();
    tx.append_change(&conv_set(other, Some("cc"), 6))
        .await
        .unwrap();
    let mut got = tx.conversation_blobs(id).await.unwrap();
    got.sort();
    assert_eq!(got, ["aa", "bb"]);
    tx.commit().await.unwrap();
}
both_engines!(
    conversation_blobs_skip_null_and_scrubbed,
    conversation_blobs_skip_null_and_scrubbed_sqlite,
    conversation_blobs_skip_null_and_scrubbed_pg
);

async fn delete_conversation_removes_row_and_stamp(store: Arc<dyn StorageAll>) {
    let c = conv("s-del");
    let stamp = Stamp {
        hlc: Hlc { ms: 1, counter: 0 },
        device_id: "dev-a".into(),
    };
    let mut tx = store.begin_write().await.unwrap();
    tx.insert_conversation(&c).await.unwrap();
    tx.claim(c.id, StampField::Create, &stamp, StampRule::Earlier)
        .await
        .unwrap();
    tx.delete_conversation(c.id).await.unwrap();
    assert_eq!(tx.table_counts().await.unwrap().conversations, 0);
    assert!(
        tx.claim(c.id, StampField::Create, &stamp, StampRule::Earlier)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
}
both_engines!(
    delete_conversation_removes_row_and_stamp,
    delete_conversation_removes_row_and_stamp_sqlite,
    delete_conversation_removes_row_and_stamp_pg
);

async fn redacted_ids_conversation(store: Arc<dyn StorageAll>) {
    let (c, n) = (Uuid::now_v7(), Uuid::now_v7());
    let mut tx = store.begin_write().await.unwrap();
    tx.append_change(&redact(c, RedactTarget::Conversation, 1))
        .await
        .unwrap();
    tx.append_change(&redact(n, RedactTarget::Node, 2))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        store
            .redacted_ids(RedactTarget::Conversation)
            .await
            .unwrap(),
        [c]
    );
    assert_eq!(store.redacted_ids(RedactTarget::Node).await.unwrap(), [n]);
}
both_engines!(
    redacted_ids_conversation,
    redacted_ids_conversation_sqlite,
    redacted_ids_conversation_pg
);

fn rev(ms: u64) -> Hlc {
    Hlc { ms, counter: 0 }
}

async fn dismiss_loser_roundtrip(store: Arc<dyn StorageAll>) {
    let (identity, profile) = (PersonaSection::Identity, PersonaSection::Profile);
    store
        .dismiss_loser(identity, rev(1), "dev-a")
        .await
        .unwrap();
    store
        .dismiss_loser(identity, rev(2), "dev-a")
        .await
        .unwrap();
    store
        .dismiss_loser(identity, rev(2), "dev:b")
        .await
        .unwrap();
    store.dismiss_loser(profile, rev(3), "dev-a").await.unwrap();
    let mut got = store.dismissed_losers(identity).await.unwrap();
    got.sort();
    assert_eq!(
        got,
        [
            (rev(1), "dev-a".to_owned()),
            (rev(2), "dev-a".to_owned()),
            (rev(2), "dev:b".to_owned())
        ]
    );
    assert_eq!(
        store.dismissed_losers(profile).await.unwrap(),
        [(rev(3), "dev-a".to_owned())]
    );
}
both_engines!(
    dismiss_loser_roundtrip,
    dismiss_loser_roundtrip_sqlite,
    dismiss_loser_roundtrip_pg
);

async fn dismiss_loser_idempotent(store: Arc<dyn StorageAll>) {
    for _ in 0..2 {
        store
            .dismiss_loser(PersonaSection::Identity, rev(5), "dev-a")
            .await
            .unwrap();
    }
    assert_eq!(
        store
            .dismissed_losers(PersonaSection::Identity)
            .await
            .unwrap(),
        [(rev(5), "dev-a".to_owned())]
    );
}
both_engines!(
    dismiss_loser_idempotent,
    dismiss_loser_idempotent_sqlite,
    dismiss_loser_idempotent_pg
);

async fn dismissed_keys_ignore_other_meta(store: Arc<dyn StorageAll>) {
    let device = store.device_id().to_owned();
    for &section in PersonaSection::ALL {
        assert!(store.dismissed_losers(section).await.unwrap().is_empty());
    }
    store
        .dismiss_loser(PersonaSection::Profile, rev(1), "dev-a")
        .await
        .unwrap();
    assert_eq!(store.device_id(), device);
    assert!(!store.purge_pending().await.unwrap());
    for &section in PersonaSection::ALL {
        let want = usize::from(section == PersonaSection::Profile);
        assert_eq!(store.dismissed_losers(section).await.unwrap().len(), want);
    }
}
both_engines!(
    dismissed_keys_ignore_other_meta,
    dismissed_keys_ignore_other_meta_sqlite,
    dismissed_keys_ignore_other_meta_pg
);

const JUNK_KEYS: [&str; 5] = [
    "personaXdismissed:identity:0000000000009.00000:dev-x",
    "PERSONA_DISMISSED:identity:0000000000009.00000:dev-x",
    "persona_dismissed:Identity:0000000000009.00000:dev-x",
    "persona_dismissed:identity:not-a-rev:dev-x",
    "persona_dismissed:identity:",
];

fn only_real_identity_row(got: Vec<(Hlc, String)>) {
    assert_eq!(got, [(rev(4), "dev-a".to_owned())]);
}

#[tokio::test]
async fn dismissed_range_not_like_sqlite() {
    use sqlx::{Connection, SqliteConnection};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cloud.db");
    let store = hippocampus::storage::sqlite::SqliteStorage::open_with(
        &path,
        hippocampus::storage::sqlite::Role::Cloud,
    )
    .await
    .unwrap();
    store
        .dismiss_loser(PersonaSection::Identity, rev(4), "dev-a")
        .await
        .unwrap();
    let mut conn = SqliteConnection::connect(&format!("sqlite://{}", path.display()))
        .await
        .unwrap();
    for key in JUNK_KEYS {
        sqlx::query("INSERT INTO local_meta (key, value) VALUES (?1, '1')")
            .bind(key)
            .execute(&mut conn)
            .await
            .unwrap();
    }
    only_real_identity_row(
        store
            .dismissed_losers(PersonaSection::Identity)
            .await
            .unwrap(),
    );
}

#[tokio::test]
#[ignore = "needs HIPPOCAMPUS_TEST_PG_URL"]
async fn dismissed_range_not_like_pg() {
    use sqlx::{Connection, PgConnection};
    let Some(engine) = PgEngine::create().await else {
        return;
    };
    let store = engine.open_cloud().await;
    store
        .dismiss_loser(PersonaSection::Identity, rev(4), "dev-a")
        .await
        .unwrap();
    let mut conn = PgConnection::connect_with(&engine.options()).await.unwrap();
    for key in JUNK_KEYS {
        sqlx::query("INSERT INTO local_meta (key, value) VALUES ($1, '1')")
            .bind(key)
            .execute(&mut conn)
            .await
            .unwrap();
    }
    only_real_identity_row(
        store
            .dismissed_losers(PersonaSection::Identity)
            .await
            .unwrap(),
    );
}
