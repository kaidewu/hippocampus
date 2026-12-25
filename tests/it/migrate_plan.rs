use crate::agentk_fixture;

use std::path::{Path, PathBuf};

use agentk_fixture::*;
use hippocampus::domain::{
    AttachmentOwner, Author, DocKind, EnglishCheck, NodeType, OriginalEntity, OriginalField,
    PersonaSection, conversation_id, document_id, text_hash,
};
use hippocampus::services::migrate::plan::{Tally, entity_count};
use hippocampus::services::migrate::{MigrateError, Plan, plan, read_agent_k};
use hippocampus::storage::{NewDocument, NewNode, NewOriginal};
use sha2::{Digest, Sha256};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection};
use tempfile::TempDir;

async fn fixture() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap();
    let path = build(dir.path()).await;
    (dir, path)
}

async fn run(path: &Path) -> Result<Plan, MigrateError> {
    plan(read_agent_k(path).await?, &EnglishCheck::new())
}

async fn planned() -> Plan {
    let (_dir, path) = fixture().await;
    run(&path).await.unwrap()
}

async fn mutated(sql: &'static str) -> MigrateError {
    let (_dir, path) = fixture().await;
    exec(&path, sql).await;
    run(&path).await.unwrap_err()
}

fn assert_bad(err: MigrateError, table: &str, expected: &str) {
    match err {
        MigrateError::BadSource { table: t, what, .. } => {
            assert_eq!((t, what), (table, expected));
        }
        other => panic!("expected BadSource, got {other:?}"),
    }
}

fn node<'a>(p: &'a Plan, name: &str) -> &'a NewNode {
    p.nodes.iter().find(|n| n.name == name).unwrap()
}

fn doc<'a>(p: &'a Plan, text: &str) -> &'a NewDocument {
    p.documents.iter().find(|d| d.text == text).unwrap()
}

fn aliases(p: &Plan, name: &str) -> Vec<String> {
    let id = node(p, name).id;
    p.aliases
        .iter()
        .filter(|a| a.node_id == id)
        .map(|a| a.alias.clone())
        .collect()
}

fn edge_note<'a>(p: &'a Plan, src: &str, dst: &str) -> Option<&'a str> {
    let (s, d) = (node(p, src).id, node(p, dst).id);
    let (e, _) = p
        .edges
        .iter()
        .find(|(e, _)| e.src == s && e.dst == d)
        .unwrap();
    e.note.as_deref()
}

fn originals_of(p: &Plan, id: uuid::Uuid) -> Vec<&NewOriginal> {
    p.originals.iter().filter(|o| o.entity_id == id).collect()
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn sha(path: &Path) -> Vec<u8> {
    Sha256::digest(std::fs::read(path).unwrap()).to_vec()
}

#[tokio::test]
async fn missing_path_is_source_missing() {
    let dir = TempDir::new().unwrap();
    let err = read_agent_k(&dir.path().join("nope.sqlite"))
        .await
        .unwrap_err();
    assert!(matches!(err, MigrateError::SourceMissing));
}

#[tokio::test]
async fn pending_wal_is_refused() {
    let (_dir, path) = fixture().await;
    let mut conn = SqliteConnectOptions::new()
        .filename(&path)
        .pragma("wal_autocheckpoint", "0")
        .connect()
        .await
        .unwrap();
    sqlx::query("INSERT INTO documents (kind, text) VALUES ('reflection', 'late write')")
        .execute(&mut conn)
        .await
        .unwrap();
    let err = read_agent_k(&path).await.unwrap_err();
    conn.close().await.unwrap();
    assert!(matches!(err, MigrateError::PendingWal { bytes } if bytes > 0));
}

#[tokio::test]
async fn other_alembic_version_is_unsupported() {
    let (_dir, path) = fixture().await;
    exec(&path, "UPDATE alembic_version SET version_num = '0011'").await;
    let err = read_agent_k(&path).await.unwrap_err();
    assert!(matches!(err, MigrateError::Unsupported { found } if found == "0011"));
}

#[tokio::test]
async fn valid_until_is_refused() {
    let err = mutated("UPDATE edges SET valid_until = '2026-12' WHERE id = 2").await;
    assert_bad(err, "edges", "valid_until is set");
}

#[tokio::test]
async fn read_leaves_checksum_and_directory_unchanged() {
    let (dir, path) = fixture().await;
    let blobs = dir.path().join("blobs");
    let (before_sha, before_dir) = (sha(&path), listing(dir.path()));
    let before_blobs = listing(&blobs);
    read_agent_k(&path).await.unwrap();
    assert_eq!(sha(&path), before_sha);
    assert_eq!(listing(dir.path()), before_dir);
    assert_eq!(listing(&blobs), before_blobs);
}

#[cfg(unix)]
#[tokio::test]
async fn read_works_in_a_read_only_directory() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, path) = fixture().await;
    let blobs = dir.path().join("blobs");
    let (before_sha, before_dir) = (sha(&path), listing(dir.path()));
    let before_blobs = listing(&blobs);
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o500)).unwrap();
    std::fs::set_permissions(&blobs, std::fs::Permissions::from_mode(0o500)).unwrap();
    let rows = read_agent_k(&path).await;
    std::fs::set_permissions(&blobs, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    rows.unwrap();
    assert_eq!(sha(&path), before_sha);
    assert_eq!(listing(dir.path()), before_dir);
    assert_eq!(listing(&blobs), before_blobs);
}

#[tokio::test]
async fn read_returns_source_counts_and_checksum() {
    let (_dir, path) = fixture().await;
    let rows = read_agent_k(&path).await.unwrap();
    assert_eq!(rows.counts, SOURCE_COUNTS);
    let hex: String = sha(&path).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(rows.sha256, hex);
}

#[tokio::test]
async fn report_matches_expected() {
    assert_eq!(planned().await.report, expected_report());
}

#[tokio::test]
async fn plan_carries_source_checksum() {
    let (_dir, path) = fixture().await;
    let rows = read_agent_k(&path).await.unwrap();
    let hex = rows.sha256.clone();
    assert_eq!(plan(rows, &EnglishCheck::new()).unwrap().source_sha256, hex);
}

#[test]
fn identity_check_rejects_unbalanced_counts() {
    let none = Tally::default();
    let dropped = Tally::with(&["gone"]);
    let mut one = dropped.clone();
    one.bump("gone");
    assert!(entity_count("nodes", 5, 4, &one, &none).is_ok());
    assert!(matches!(
        entity_count("nodes", 5, 5, &one, &none),
        Err(MigrateError::PlanMismatch { entity: "nodes" })
    ));
    assert!(entity_count("nodes", 5, 6, &dropped, &one).is_ok());
}

#[tokio::test]
async fn types_are_mapped() {
    let p = planned().await;
    assert_eq!(node(&p, "Overthinking loop").node_type, NodeType::Theme);
    assert_eq!(node(&p, "Left knee strain").node_type, NodeType::Health);
    assert_eq!(node(&p, "Blue raincoat").node_type, NodeType::Item);
    assert_eq!(node(&p, "Lior Brandt").node_type, NodeType::Self_);
}

#[tokio::test]
async fn occasion_node_and_its_edges_are_dropped() {
    let p = planned().await;
    assert!(p.nodes.iter().all(|n| n.name != "Birthday dinner"));
    assert!(p.aliases.iter().all(|a| a.alias != "cumple"));
    let pottery = node(&p, "Pottery fair").id;
    let lior = node(&p, "Lior Brandt").id;
    assert_eq!(p.edges.iter().filter(|(e, _)| e.src == lior).count(), 4);
    assert!(p.edges.iter().any(|(e, _)| e.dst == pottery));
}

#[tokio::test]
async fn node_fields_are_kept_whole_and_stamped_with_source_time() {
    let p = planned().await;
    let slow = node(&p, "Slow mornings");
    assert_eq!(slow.summary.as_deref(), Some(long_summary().as_str()));
    assert_eq!(slow.at_ms, node_ms(3));
    assert_eq!(node(&p, "Mara Quint").summary, None);
    assert_eq!(node(&p, "Lior Brandt").at_ms, node_ms(1));
}

#[tokio::test]
async fn aliases_follow_the_fold_rules() {
    let p = planned().await;
    assert_eq!(aliases(&p, "Mara Quint"), ["Mara", "Mari"]);
    assert_eq!(aliases(&p, "Sobremesa"), ["sobremesa larga"]);
    assert!(aliases(&p, "Blue raincoat").is_empty());
    assert!(aliases(&p, "Left knee strain").is_empty());
}

#[tokio::test]
async fn name_original_becomes_alias_only_when_new() {
    let p = planned().await;
    assert_eq!(aliases(&p, "Calm"), ["Calma"]);
    assert_eq!(aliases(&p, "Slow mornings"), ["mañanas lentas"]);
    let calma = p.aliases.iter().find(|a| a.alias == "Calma").unwrap();
    assert_eq!((calma.norm.as_str(), calma.at_ms), ("calma", node_ms(8)));
}

#[tokio::test]
async fn edge_notes_fold_occurred_confidence_and_valid_from() {
    let p = planned().await;
    assert_eq!(
        edge_note(&p, "Mara Quint", "Calm"),
        Some("Feels calm around her. (confidence 0.7)")
    );
    assert_eq!(
        edge_note(&p, "Blue raincoat", "Left knee strain"),
        Some("occurred 2026-06-01; confidence 0.6; since 2026-01")
    );
    assert_eq!(
        edge_note(&p, "Lior Brandt", "Mara Quint"),
        Some("occurred 2026-03-14")
    );
    assert_eq!(
        edge_note(&p, "Lior Brandt", "Overthinking loop"),
        Some("Recurring pattern. (since 2025-05)")
    );
    assert_eq!(
        edge_note(&p, "Lior Brandt", "Slow mornings"),
        Some("Starts the day slowly.")
    );
}

#[tokio::test]
async fn long_edge_note_and_source_doc_are_kept() {
    let p = planned().await;
    assert_eq!(
        edge_note(&p, "Lior Brandt", "Pottery fair"),
        Some(long_note().as_str())
    );
    let (edge, _) = p
        .edges
        .iter()
        .find(|(e, _)| e.dst == node(&p, "Pottery fair").id)
        .unwrap();
    let linked = doc(&p, "Fui a dar un paseo lento junto al mar.");
    assert_eq!(edge.source_doc_id, Some(linked.id));
}

#[tokio::test]
async fn edge_ids_and_times_come_from_source() {
    let p = planned().await;
    let (e, t) = p.edges.iter().find(|(e, _)| e.at_ms == edge_ms(2)).unwrap();
    assert_eq!(e.id, hippocampus::domain::edge_id(&e.src, &e.dst, t));
    assert_eq!(e.edge_type, "close_to");
}

#[tokio::test]
async fn document_with_original_is_inverted() {
    let p = planned().await;
    let d = doc(&p, "Fui a dar un paseo lento junto al mar.");
    assert_eq!(d.lang.as_str(), "es");
    assert_eq!(d.id, document_id(&text_hash(&d.text)));
    let originals = originals_of(&p, d.id);
    assert_eq!(originals.len(), 1);
    let o = originals[0];
    assert_eq!(
        (o.entity, o.field, o.lang.as_str(), o.text.as_str()),
        (
            OriginalEntity::Document,
            OriginalField::Text,
            "en",
            "I went for a slow walk by the sea."
        )
    );
}

#[tokio::test]
async fn identical_document_original_is_not_stored() {
    let p = planned().await;
    let d = doc(&p, "Notes about the overthinking loop and how it starts.");
    assert_eq!(d.lang.as_str(), "en");
    assert!(originals_of(&p, d.id).is_empty());
}

#[tokio::test]
async fn document_canonical_text_is_the_original_verbatim() {
    let p = planned().await;
    let d = doc(&p, "today was calm!!");
    assert_eq!(d.lang.as_str(), "en");
    assert_eq!(originals_of(&p, d.id)[0].text, "Today was calm.");
    assert_eq!(doc(&p, "Ok, vale, fine.").lang.as_str(), "und");
}

#[tokio::test]
async fn documents_without_original_are_detected() {
    let p = planned().await;
    let five = doc(
        &p,
        "The pottery fair was busy and loud, but I enjoyed every minute of it.",
    );
    let eight = doc(
        &p,
        "We chatted about the pottery fair and what to bring next year.",
    );
    assert_eq!(five.lang.as_str(), "en");
    assert_eq!(eight.lang.as_str(), "en");
    assert!(originals_of(&p, five.id).is_empty());
}

#[tokio::test]
async fn kinds_and_authors_follow_the_mapping() {
    let p = planned().await;
    let kind = |t: &str| {
        let d = doc(&p, t);
        (d.kind, d.author)
    };
    assert_eq!(
        kind("Notes about the overthinking loop and how it starts."),
        (DocKind::Analysis, Author::User)
    );
    assert_eq!(kind("today was calm!!"), (DocKind::Journal, Author::User));
    assert_eq!(
        kind("Fui a dar un paseo lento junto al mar."),
        (DocKind::Reflection, Author::Agent)
    );
    assert_eq!(
        kind("We chatted about the pottery fair and what to bring next year."),
        (DocKind::Reflection, Author::Agent)
    );
}

#[tokio::test]
async fn document_metadata_comes_from_source() {
    let p = planned().await;
    let d = doc(&p, "Notes about the overthinking loop and how it starts.");
    assert_eq!(d.occurred_at.as_deref(), Some("2026-06-20"));
    assert_eq!((d.client.as_str(), d.at_ms), ("agent-k", doc_ms(2)));
}

#[tokio::test]
async fn duplicate_documents_merge_and_links_are_remapped() {
    let p = planned().await;
    let rest: Vec<_> = p
        .documents
        .iter()
        .filter(|d| d.text == "Hablamos del descanso.")
        .collect();
    assert_eq!(rest.len(), 1);
    let id = rest[0].id;
    let linked: Vec<_> = p
        .links
        .iter()
        .filter(|l| l.doc_id == id)
        .map(|l| l.node_id)
        .collect();
    assert_eq!(linked.len(), 2);
    assert!(linked.contains(&node(&p, "Mara Quint").id));
    assert!(linked.contains(&node(&p, "Slow mornings").id));
    assert_eq!(originals_of(&p, id).len(), 1);
}

#[tokio::test]
async fn links_drop_dropped_nodes_and_carry_document_time() {
    let p = planned().await;
    assert_eq!(p.links.len(), 8);
    let walk = doc(&p, "Fui a dar un paseo lento junto al mar.").id;
    let at = p.links.iter().find(|l| l.doc_id == walk).unwrap().at_ms;
    assert_eq!(at, doc_ms(1));
}

#[tokio::test]
async fn merged_edge_note_original_is_kept_as_note_merged() {
    let p = planned().await;
    let edge = p
        .edges
        .iter()
        .find(|(e, _)| e.at_ms == edge_ms(1))
        .unwrap()
        .0
        .id;
    let o = originals_of(&p, edge);
    let merged = o
        .iter()
        .find(|o| o.field == OriginalField::NoteMerged)
        .unwrap();
    assert_eq!(
        (merged.lang.as_str(), merged.text.as_str()),
        ("es", "Nota fusionada.")
    );
    let note = o.iter().find(|o| o.field == OriginalField::Note).unwrap();
    assert_eq!(note.text, "Empieza el día despacio.");
}

#[tokio::test]
async fn node_originals_keep_name_and_summary_translations() {
    let p = planned().await;
    let slow = originals_of(&p, node(&p, "Slow mornings").id);
    assert_eq!(slow.len(), 2);
    assert!(
        slow.iter()
            .any(|o| o.field == OriginalField::Name && o.text == "Mañanas lentas")
    );
    assert!(
        slow.iter()
            .any(|o| o.field == OriginalField::Summary && o.text == "Inicio tranquilo.")
    );
}

#[tokio::test]
async fn equal_originals_are_not_stored() {
    let p = planned().await;
    assert!(originals_of(&p, node(&p, "Overthinking loop").id).is_empty());
    let calm_edge = p
        .edges
        .iter()
        .find(|(e, _)| e.at_ms == edge_ms(3))
        .unwrap()
        .0
        .id;
    assert!(originals_of(&p, calm_edge).is_empty());
}

#[tokio::test]
async fn persona_sections_and_profile_are_composed() {
    let p = planned().await;
    assert_eq!(p.persona.len(), 6);
    let get = |s: PersonaSection| p.persona.iter().find(|(k, _)| *k == s).unwrap().1.clone();
    assert_eq!(get(PersonaSection::Profile), PROFILE_TEXT);
    assert_eq!(get(PersonaSection::Identity), long_identity());
    assert_eq!(
        get(PersonaSection::TastesLikes),
        "Likes glazed bowls and rain."
    );
}

#[tokio::test]
async fn unknown_node_type_fails() {
    let err = mutated(
        "INSERT INTO node_types (name) VALUES ('Mystery');
         INSERT INTO nodes (id, type_id, canonical_name, created_at) VALUES
           (11, (SELECT id FROM node_types WHERE name = 'Mystery'), 'Zed', '2026-07-01 08:00:11')",
    )
    .await;
    assert_bad(err, "nodes", "unknown node type");
}

#[tokio::test]
async fn invalid_edge_type_fails() {
    let err = mutated(
        "INSERT INTO edge_types (name) VALUES ('Bad Type');
         INSERT INTO edges (id, src_id, dst_id, type_id) VALUES
           (8, 1, 2, (SELECT id FROM edge_types WHERE name = 'Bad Type'))",
    )
    .await;
    assert_bad(err, "edges", "invalid edge type");
}

#[tokio::test]
async fn unknown_original_field_fails() {
    let err =
        mutated("INSERT INTO translation_originals VALUES ('node', 1, 'title', 'es', 'x')").await;
    assert_bad(err, "translation_originals", "unknown original field");
}

#[tokio::test]
async fn bad_source_lang_fails() {
    let err =
        mutated("INSERT INTO translation_originals VALUES ('node', 1, 'summary', 'ES', 'x')").await;
    assert_bad(err, "translation_originals", "bad language tag");
}

#[tokio::test]
async fn non_array_aliases_fail() {
    let err = mutated("UPDATE nodes SET aliases = '{\"a\": 1}' WHERE id = 2").await;
    assert_bad(err, "nodes", "aliases is not a JSON string array");
}

#[tokio::test]
async fn empty_document_text_fails() {
    let err = mutated("UPDATE documents SET text = '' WHERE id = 5").await;
    assert_bad(err, "documents", "empty document text");
}

#[tokio::test]
async fn names_colliding_after_mapping_fail() {
    let err = mutated(
        "INSERT INTO nodes (id, type_id, canonical_name, created_at) VALUES
           (11, (SELECT id FROM node_types WHERE name = 'Formulation'), 'X', '2026-07-01 08:00:11'),
           (12, (SELECT id FROM node_types WHERE name = 'Theme'), 'x', '2026-07-01 08:00:12')",
    )
    .await;
    assert_bad(err, "nodes", "name collides after type mapping");
}

#[tokio::test]
async fn merged_documents_with_different_translations_fail() {
    let err =
        mutated("UPDATE documents SET text = 'We talked about something else.' WHERE id = 7").await;
    assert_bad(
        err,
        "documents",
        "duplicate text with a different translation",
    );
}

async fn mutated_files(change: impl FnOnce(&Path)) -> MigrateError {
    let (dir, path) = fixture().await;
    change(dir.path());
    run(&path).await.unwrap_err()
}

#[tokio::test]
async fn missing_blob_file_fails() {
    let err = mutated_files(|d| std::fs::remove_file(blob_file(d, "cake")).unwrap()).await;
    assert_bad(err, "blobs", "blob file missing");
}

#[tokio::test]
async fn longer_blob_file_fails() {
    let err = mutated_files(|d| {
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(blob_file(d, "cake"))
            .unwrap();
        std::io::Write::write_all(&mut f, b"!").unwrap();
    })
    .await;
    assert_bad(err, "blobs", "blob size mismatch");
}

#[tokio::test]
async fn same_length_other_bytes_fail() {
    let err = mutated_files(|d| {
        let path = blob_file(d, "cake");
        let len = std::fs::metadata(&path).unwrap().len() as usize;
        std::fs::write(path, vec![b'x'; len]).unwrap();
    })
    .await;
    assert_bad(err, "blobs", "blob hash mismatch");
}

#[tokio::test]
async fn ephemeral_blob_fails() {
    let err = mutated(
        "UPDATE blobs SET retention = 'ephemeral', expires_at = '2026-08-01 00:00:00' WHERE rowid = 2",
    )
    .await;
    assert_bad(err, "blobs", "ephemeral blob");
}

#[tokio::test]
async fn unparsable_conversation_time_fails() {
    let err = mutated("UPDATE conversations SET started_at = 'yesterday' WHERE id = 1").await;
    assert_bad(err, "conversations", "missing or unparsable timestamp");
}

#[tokio::test]
async fn blob_plan_points_into_the_blob_dir() {
    let (dir, path) = fixture().await;
    let p = run(&path).await.unwrap();
    assert_eq!(p.blobs.len(), 5);
    for (planned, (name, _, mime, bytes)) in p.blobs.iter().zip(BLOBS) {
        assert_eq!(planned.blob.sha256, blob_sha(name));
        assert_eq!(planned.blob.mime, mime);
        assert_eq!(planned.blob.size, bytes.len() as i64);
        assert_eq!(planned.src, blob_file(dir.path(), name));
        assert_eq!(planned.src.parent().unwrap(), dir.path().join("blobs"));
    }
    assert_eq!(p.blobs[0].blob.at_ms, ms(4, 11, 1));
}

#[tokio::test]
async fn attachments_map_owners_and_drop_by_reason() {
    let p = planned().await;
    assert_eq!(p.attachments.len(), 4);
    let raincoat = blob_sha("raincoat");
    let on = |owner_id, sha: &str| {
        p.attachments
            .iter()
            .find(|a| a.owner_id == owner_id && a.blob_sha256 == sha)
    };
    let a = on(node(&p, "Blue raincoat").id, &raincoat).unwrap();
    assert_eq!(a.owner, AttachmentOwner::Node);
    assert_eq!(a.caption.as_deref(), Some("Raincoat on the hook"));
    assert_eq!(a.at_ms, ms(4, 12, 1));
    let d = on(doc(&p, "Hablamos del descanso.").id, &blob_sha("notes")).unwrap();
    assert_eq!(d.owner, AttachmentOwner::Document);
    assert_eq!(
        p.attachments
            .iter()
            .filter(|a| a.blob_sha256 == blob_sha("notes"))
            .count(),
        1
    );
    assert!(
        on(
            doc(&p, "Fui a dar un paseo lento junto al mar.").id,
            &raincoat
        )
        .is_some()
    );
    let bowl = on(node(&p, "Slow mornings").id, &blob_sha("bowl")).unwrap();
    assert_eq!(bowl.caption, None);
    assert!(
        p.attachments
            .iter()
            .all(|a| a.blob_sha256 != blob_sha("cake"))
    );
}

#[tokio::test]
async fn conversations_are_planned_verbatim() {
    let p = planned().await;
    assert_eq!(p.conversations.len(), 3);
    for (i, c) in p.conversations.iter().enumerate() {
        assert_eq!(c.id, conversation_id(&c.client, CONV_EXTERNAL[i]));
        assert_eq!(c.external_id, CONV_EXTERNAL[i]);
        assert_eq!(c.text, CONV_TEXT[i]);
        assert_eq!((c.started_at, c.ended_at), CONV_TIMES[i]);
        assert_eq!(c.raw_sha256, None);
        assert_eq!(c.at_ms, ms(5, 10, i as u32 + 1));
    }
    let first = &p.conversations[0];
    assert!(first.text.contains('\r'));
    assert_eq!(
        (first.client.as_str(), first.title.as_str(), first.msg_count),
        ("claude-code", "Glaze notes", Some(12))
    );
    assert_eq!(first.project.as_deref(), Some("pottery-site"));
    let last = &p.conversations[2];
    assert_eq!((&last.project, last.msg_count), (&None, None));
}

#[tokio::test]
async fn session_id_must_equal_external_id() {
    let err = mutated("UPDATE conversations SET session_id = 'other' WHERE id = 1").await;
    assert_bad(err, "conversations", "session_id differs from external_id");
}

#[tokio::test]
async fn conversation_guards_fail() {
    let cases = [
        (
            "UPDATE conversations SET source = 'Claude Code' WHERE id = 1",
            "bad conversation source",
        ),
        (
            "UPDATE conversations SET external_id = NULL WHERE id = 3",
            "conversation without external_id",
        ),
        (
            "UPDATE conversations SET content = '  ' WHERE id = 2",
            "empty conversation",
        ),
        (
            "UPDATE conversations SET title = '' WHERE id = 2",
            "empty conversation",
        ),
        (
            "UPDATE conversations SET msg_count = -1 WHERE id = 1",
            "negative msg_count",
        ),
    ];
    for (sql, what) in cases {
        assert_bad(mutated(sql).await, "conversations", what);
    }
}

#[tokio::test]
async fn dangling_attachment_owners_fail() {
    let (_dir, path) = fixture().await;
    exec_no_fk(
        &path,
        "UPDATE node_attachment SET node_id = 99 WHERE rowid = 1",
    )
    .await;
    assert_bad(
        run(&path).await.unwrap_err(),
        "node_attachment",
        "dangling node reference",
    );
    let (_dir, path) = fixture().await;
    exec_no_fk(
        &path,
        "UPDATE document_attachment SET document_id = 99 WHERE rowid = 1",
    )
    .await;
    assert_bad(
        run(&path).await.unwrap_err(),
        "document_attachment",
        "dangling document reference",
    );
}

#[tokio::test]
async fn attachment_to_unknown_blob_fails() {
    let (_dir, path) = fixture().await;
    exec_no_fk(
        &path,
        "UPDATE node_attachment SET sha256 = lower(hex(zeroblob(32))) WHERE rowid = 1",
    )
    .await;
    assert_bad(
        run(&path).await.unwrap_err(),
        "node_attachment",
        "unknown blob",
    );
}
