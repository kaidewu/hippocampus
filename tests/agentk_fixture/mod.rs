#![allow(dead_code)]

use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use hippocampus::schemas::{EntityCount, MigrationReport, ReasonCount};
use hippocampus::services::migrate::SourceCounts;
use sha2::{Digest, Sha256};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode};
use sqlx::{ConnectOptions, Connection};

const SCHEMA: &str = include_str!("../fixtures/agentk_schema.sql");

pub const SOURCE_COUNTS: SourceCounts = SourceCounts {
    nodes: 10,
    alias_elems: 8,
    edges: 7,
    documents: 8,
    links: 10,
    originals: 15,
    sections: 5,
    profiles: 1,
    conversations: 3,
    blobs: 5,
    attachments: 6,
};

pub const PROFILE_TEXT: &str = "Name: Lior Brandt\nBorn: 1992-04-11\nBirthplace: Valencia\nNationality: Spanish\nTraits: curious, stubborn\nTalk to me: Short answers first.";

pub fn filler(n: usize) -> String {
    let body: String = "slow morning ".repeat(n).chars().take(n - 1).collect();
    format!("{body}.")
}

pub fn ms(day: u32, hour: u32, sec: u32) -> i64 {
    NaiveDate::from_ymd_opt(2026, 7, day)
        .and_then(|d| d.and_hms_opt(hour, 0, sec))
        .map(|t| t.and_utc().timestamp_millis())
        .unwrap_or_default()
}

pub fn node_ms(id: u32) -> i64 {
    ms(1, 8, id)
}

pub fn edge_ms(id: u32) -> i64 {
    ms(2, 9, id)
}

pub fn doc_ms(id: u32) -> i64 {
    ms(3, 10, id)
}

const NODES: &str = "
INSERT INTO node_types (name) VALUES ('Self'), ('Person'), ('Place'), ('Event'), ('Theme'),
  ('Emotion'), ('Goal'), ('OpenThread'), ('Value'), ('Term'), ('Routine'), ('Brand'),
  ('Formulation'), ('Injury'), ('Garment'), ('Outfit'), ('Occasion');
INSERT INTO edge_types (name) VALUES ('relates_to'), ('close_to'), ('feels'), ('about');
INSERT INTO alembic_version VALUES ('0012');
INSERT INTO nodes (id, type_id, canonical_name, aliases, summary, created_at) VALUES
 (1, (SELECT id FROM node_types WHERE name = 'Self'), 'Lior Brandt', NULL, 'Ceramics teacher who loves quiet mornings.', '2026-07-01 08:00:01'),
 (2, (SELECT id FROM node_types WHERE name = 'Person'), 'Mara Quint', '[\"Mara\",\"MARA\",\" Mari \"]', NULL, '2026-07-01 08:00:02'),
 (3, (SELECT id FROM node_types WHERE name = 'Theme'), 'Slow mornings', '[\"mañanas lentas\"]', 'placeholder', '2026-07-01 08:00:03'),
 (4, (SELECT id FROM node_types WHERE name = 'Formulation'), 'Overthinking loop', NULL, 'A loop of worry.', '2026-07-01 08:00:04'),
 (5, (SELECT id FROM node_types WHERE name = 'Injury'), 'Left knee strain', '[]', NULL, '2026-07-01 08:00:05'),
 (6, (SELECT id FROM node_types WHERE name = 'Garment'), 'Blue raincoat', '[\"Blue Raincoat\"]', NULL, '2026-07-01 08:00:06'),
 (7, (SELECT id FROM node_types WHERE name = 'Term'), 'Sobremesa', '[\"sobremesa larga\",\"\"]', 'Lingering at the table after a meal.', '2026-07-01 08:00:07'),
 (8, (SELECT id FROM node_types WHERE name = 'Emotion'), 'Calm', NULL, NULL, '2026-07-01 08:00:08'),
 (9, (SELECT id FROM node_types WHERE name = 'Occasion'), 'Birthday dinner', '[\"cumple\"]', NULL, '2026-07-01 08:00:09'),
 (10, (SELECT id FROM node_types WHERE name = 'Event'), 'Pottery fair', NULL, NULL, '2026-07-01 08:00:10');
";

const DOCS: &str = "
INSERT INTO documents (id, kind, text, occurred_at, created_at) VALUES
 (1, 'reflection', 'I went for a slow walk by the sea.', NULL, '2026-07-03 10:00:01'),
 (2, 'analysis', 'Notes about the overthinking loop and how it starts.', '2026-06-20', '2026-07-03 10:00:02'),
 (3, 'journal', 'Today was calm.', NULL, '2026-07-03 10:00:03'),
 (4, 'reflection', 'Mixed note.', NULL, '2026-07-03 10:00:04'),
 (5, 'reflection', 'The pottery fair was busy and loud, but I enjoyed every minute of it.', NULL, '2026-07-03 10:00:05'),
 (6, 'analysis', 'We talked about rest.', NULL, '2026-07-03 10:00:06'),
 (7, 'analysis', 'We talked about rest.', NULL, '2026-07-03 10:00:07'),
 (8, 'conversation', 'We chatted about the pottery fair and what to bring next year.', NULL, '2026-07-03 10:00:08');
INSERT INTO node_document (node_id, document_id) VALUES
 (1,1), (3,1), (4,2), (8,3), (10,5), (2,6), (2,7), (3,7), (9,1), (1,8);
";

const EDGES: &str = "
INSERT INTO edges (id, src_id, dst_id, type_id, note, confidence, occurred_at, source_doc_id, created_at, valid_from) VALUES
 (1, 1, 3, (SELECT id FROM edge_types WHERE name = 'relates_to'), 'Starts the day slowly.', 1.0, NULL, NULL, '2026-07-02 09:00:01', '2026-07-02'),
 (2, 1, 2, (SELECT id FROM edge_types WHERE name = 'close_to'), NULL, 1.0, '2026-03-14', NULL, '2026-07-02 09:00:02', '2026-07-02'),
 (3, 2, 8, (SELECT id FROM edge_types WHERE name = 'feels'), 'Feels calm around her.', 0.7, NULL, NULL, '2026-07-02 09:00:03', '2026-07-02'),
 (4, 1, 4, (SELECT id FROM edge_types WHERE name = 'about'), 'Recurring pattern.', 1.0, NULL, NULL, '2026-07-02 09:00:04', '2025-05'),
 (5, 1, 9, (SELECT id FROM edge_types WHERE name = 'relates_to'), NULL, 1.0, NULL, NULL, '2026-07-02 09:00:05', '2026-07-02'),
 (6, 1, 10, (SELECT id FROM edge_types WHERE name = 'about'), 'placeholder', 1.0, NULL, 1, '2026-07-02 09:00:06', '2026-07-02'),
 (7, 6, 5, (SELECT id FROM edge_types WHERE name = 'relates_to'), NULL, 0.6, '2026-06-01', NULL, '2026-07-02 09:00:07', '2026-01');
";

const ORIGINALS: &str = "
INSERT INTO translation_originals (kind, row_id, field, source_lang, text) VALUES
 ('document', 1, 'text', 'es', 'Fui a dar un paseo lento junto al mar.'),
 ('document', 2, 'text', 'en', 'Notes about the overthinking loop and how it starts.'),
 ('document', 3, 'text', 'en', 'today was calm!!'),
 ('document', 4, 'text', 'und', 'Ok, vale, fine.'),
 ('document', 6, 'text', 'es', 'Hablamos del descanso.'),
 ('document', 7, 'text', 'es', 'Hablamos del descanso.'),
 ('node', 3, 'canonical_name', 'es', 'Mañanas lentas'),
 ('node', 8, 'canonical_name', 'es', 'Calma'),
 ('node', 3, 'summary', 'es', 'Inicio tranquilo.'),
 ('node', 4, 'summary', 'en', 'A loop of worry.'),
 ('node', 9, 'canonical_name', 'es', 'Cena de cumpleaños'),
 ('edge', 1, 'note', 'es', 'Empieza el día despacio.'),
 ('edge', 1, 'note@edge:999', 'es', 'Nota fusionada.'),
 ('edge', 3, 'note', 'en', 'Feels calm around her.'),
 ('edge', 5, 'note', 'es', 'Relación.');
";

const PERSONA: &str = "
INSERT INTO persona_sections (key, title, content_markdown, updated_by) VALUES
 ('identity', 'Identity', 'placeholder', 'agent'),
 ('ideology_values', 'Values', 'Values honesty and patience.', 'agent'),
 ('tastes_likes', 'Tastes', 'Likes glazed bowls and rain.', 'agent'),
 ('dislikes_boundaries', 'Boundaries', 'Dislikes loud mornings.', 'agent'),
 ('communication_patterns', 'Communication', 'Prefers short direct answers.', 'agent');
INSERT INTO user_profile (id, name, birth_date, birthplace, nationality, about, traits_json, talk_to_me, onboarding_state) VALUES
 (1, 'Lior Brandt', '1992-04-11', 'Valencia', 'Spanish', NULL, '[\"curious\",\"stubborn\"]', 'Short answers first.', 'completed');
";

pub const BLOBS: [(&str, &str, &str, &[u8]); 5] = [
    (
        "raincoat",
        "png",
        "image/png",
        b"invented png bytes: blue raincoat on a hook",
    ),
    (
        "cake",
        "jpg",
        "image/jpeg",
        b"invented jpg bytes: birthday cake",
    ),
    (
        "notes",
        "jpg",
        "image/jpeg",
        b"invented jpg bytes: notes page",
    ),
    (
        "spare",
        "png",
        "image/png",
        b"invented png bytes: never attached",
    ),
    (
        "bowl",
        "jpg",
        "image/jpeg",
        b"invented jpg bytes: glazed bowl",
    ),
];

const NODE_ATTACHMENTS: &str = "
INSERT INTO node_attachment (node_id, sha256, caption, created_at) VALUES
 (6, ?1, 'Raincoat on the hook', '2026-07-04 12:00:01'),
 (9, ?2, 'Cake', '2026-07-04 12:00:02'),
 (3, ?3, '  ', '2026-07-04 12:00:03');
";

const DOC_ATTACHMENTS: &str = "
INSERT INTO document_attachment (document_id, sha256, caption, created_at) VALUES
 (1, ?1, 'Same photo', '2026-07-04 12:00:04'),
 (6, ?2, 'Notes page', '2026-07-04 12:00:05'),
 (7, ?2, 'Notes page', '2026-07-04 12:00:06');
";

pub const CONV_EXTERNAL: [&str; 3] = [
    "6f1c2a9e-0d4b-4c1e-9a77-3f5e2b8c1d40",
    "ses_0a1b2c3d4e5f6a7b8c9d0e1f2a",
    "chatgpt-export-0001",
];
pub const CONV_TEXT: [&str; 3] = [
    "# Glaze notes\n\n**User:** which glaze for the bowl?\r\n**Assistant:** Try the zorblax celadon.",
    "## Kiln schedule\n\nFiring plan for the week.",
    "# Market stall ideas\n\nA list of ideas.",
];
pub const CONV_TIMES: [(Option<i64>, Option<i64>); 3] = [
    (Some(1_783_242_000_250), Some(1_783_243_800_750)),
    (Some(1_783_260_000_000), Some(1_783_261_200_125)),
    (None, None),
];

const CONVERSATIONS: &str = "
INSERT INTO conversations (id, source, title, content, project, external_id, session_id, started_at, ended_at, msg_count, created_at) VALUES
 (1, 'claude-code', 'Glaze notes', ?1, 'pottery-site', '6f1c2a9e-0d4b-4c1e-9a77-3f5e2b8c1d40', '6f1c2a9e-0d4b-4c1e-9a77-3f5e2b8c1d40', '2026-07-05T09:00:00.250000+00:00', '2026-07-05T09:30:00.750000+00:00', 12, '2026-07-05 10:00:01'),
 (2, 'opencode', 'Kiln schedule', ?2, 'pottery-site', 'ses_0a1b2c3d4e5f6a7b8c9d0e1f2a', 'ses_0a1b2c3d4e5f6a7b8c9d0e1f2a', '2026-07-05T14:00:00.000000+00:00', '2026-07-05T14:20:00.125000+00:00', 4, '2026-07-05 10:00:02'),
 (3, 'chatgpt', 'Market stall ideas', ?3, NULL, 'chatgpt-export-0001', NULL, NULL, NULL, NULL, '2026-07-05 10:00:03');
";

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn blob_sha(name: &str) -> String {
    let (_, _, _, bytes) = BLOBS.iter().find(|b| b.0 == name).unwrap();
    hex(bytes)
}

pub fn blob_bytes() -> u64 {
    BLOBS.iter().map(|b| b.3.len() as u64).sum()
}

pub fn blob_file(dir: &Path, name: &str) -> PathBuf {
    let (_, ext, _, _) = BLOBS.iter().find(|b| b.0 == name).unwrap();
    dir.join("blobs").join(format!("{}.{ext}", blob_sha(name)))
}

async fn insert_archive(conn: &mut sqlx::sqlite::SqliteConnection, dir: &Path) {
    std::fs::create_dir_all(dir.join("blobs")).unwrap();
    for (i, (name, ext, mime, bytes)) in BLOBS.iter().enumerate() {
        std::fs::write(blob_file(dir, name), bytes).unwrap();
        sqlx::query(
            "INSERT INTO blobs (sha256, mime, ext, size_bytes, retention, created_at) \
             VALUES (?1, ?2, ?3, ?4, 'permanent', ?5)",
        )
        .bind(blob_sha(name))
        .bind(mime)
        .bind(ext)
        .bind(bytes.len() as i64)
        .bind(format!("2026-07-04 11:00:0{}", i + 1))
        .execute(&mut *conn)
        .await
        .unwrap();
    }
    sqlx::query(NODE_ATTACHMENTS)
        .bind(blob_sha("raincoat"))
        .bind(blob_sha("cake"))
        .bind(blob_sha("bowl"))
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query(DOC_ATTACHMENTS)
        .bind(blob_sha("raincoat"))
        .bind(blob_sha("notes"))
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query(CONVERSATIONS)
        .bind(CONV_TEXT[0])
        .bind(CONV_TEXT[1])
        .bind(CONV_TEXT[2])
        .execute(&mut *conn)
        .await
        .unwrap();
}

pub async fn build(dir: &Path) -> PathBuf {
    let path = dir.join("agent-k.sqlite");
    let mut conn = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .connect()
        .await
        .unwrap();
    for sql in [SCHEMA, NODES, DOCS, EDGES, ORIGINALS, PERSONA] {
        sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    }
    for (sql, text) in [
        ("UPDATE nodes SET summary = ?1 WHERE id = 3", long_summary()),
        ("UPDATE edges SET note = ?1 WHERE id = 6", long_note()),
        (
            "UPDATE persona_sections SET content_markdown = ?1 WHERE key = 'identity'",
            long_identity(),
        ),
    ] {
        sqlx::query(sql)
            .bind(text)
            .execute(&mut conn)
            .await
            .unwrap();
    }
    insert_archive(&mut conn, dir).await;
    conn.close().await.unwrap();
    path
}

pub fn long_summary() -> String {
    filler(2_500)
}

pub fn long_note() -> String {
    filler(600)
}

pub fn long_identity() -> String {
    filler(1_700)
}

pub async fn exec(path: &Path, sql: &'static str) {
    let mut conn = SqliteConnectOptions::new()
        .filename(path)
        .connect()
        .await
        .unwrap();
    sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    conn.close().await.unwrap();
}

pub async fn exec_no_fk(path: &Path, sql: &'static str) {
    let mut conn = SqliteConnectOptions::new()
        .filename(path)
        .foreign_keys(false)
        .connect()
        .await
        .unwrap();
    sqlx::raw_sql(sql).execute(&mut conn).await.unwrap();
    conn.close().await.unwrap();
}

fn rc(reason: &str, n: u64) -> ReasonCount {
    ReasonCount {
        reason: reason.to_owned(),
        n,
    }
}

fn ent(
    entity: &'static str,
    source: u64,
    planned: u64,
    dropped: &[(&str, u64)],
    added: &[(&str, u64)],
) -> EntityCount {
    EntityCount {
        entity,
        source,
        planned,
        dropped: dropped.iter().map(|(r, n)| rc(r, *n)).collect(),
        added: added.iter().map(|(r, n)| rc(r, *n)).collect(),
    }
}

pub fn expected_report() -> MigrationReport {
    MigrationReport {
        dry_run: true,
        entities: vec![
            ent("nodes", 10, 9, &[("dropped_type", 1)], &[]),
            ent(
                "node_aliases",
                8,
                5,
                &[
                    ("dropped_node", 1),
                    ("empty", 1),
                    ("same_as_name", 1),
                    ("duplicate", 1),
                ],
                &[("original_name", 1)],
            ),
            ent("edges", 7, 6, &[("dropped_node", 1)], &[]),
            ent("documents", 8, 7, &[("duplicate_text", 1)], &[]),
            ent(
                "node_documents",
                10,
                8,
                &[("dropped_node", 1), ("duplicate", 1)],
                &[],
            ),
            ent(
                "originals",
                15,
                9,
                &[
                    ("dropped_node", 2),
                    ("same_as_current", 3),
                    ("duplicate_text", 1),
                ],
                &[],
            ),
            ent("persona", 6, 6, &[], &[]),
            ent("conversations", 3, 3, &[], &[]),
            ent("blobs", 5, 5, &[], &[]),
            ent(
                "attachments",
                6,
                4,
                &[("dropped_node", 1), ("duplicate", 1)],
                &[],
            ),
        ],
        types: [
            ("Formulation->Theme", 1),
            ("Injury->Health", 1),
            ("Garment->Item", 1),
            ("Outfit->Item", 0),
            ("Occasion->dropped", 1),
        ]
        .map(|(r, n)| rc(r, n))
        .to_vec(),
        folded: [("occurred_at", 2), ("confidence", 2), ("valid_from", 2)]
            .map(|(r, n)| rc(r, n))
            .to_vec(),
        langs: [
            ("original:es", 2),
            ("original:en", 2),
            ("original:und", 1),
            ("detected:en", 2),
        ]
        .map(|(r, n)| rc(r, n))
        .to_vec(),
        changes: 63,
        written: None,
        blob_bytes: 171,
        blobs_unreferenced: 2,
        blob_files: None,
    }
}
