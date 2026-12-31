use std::sync::Arc;

use hippocampus::domain::{ErrorCode, Hlc, PersonaSection, persona_id, utc_day};
use hippocampus::schemas::{
    PROFILE_V, PersonaOutcome, PersonaPage, ProfileResponse, ProfileWrite, ReadInput, ReadOutput,
    RememberInput, UpdatePersonaInput,
};
use hippocampus::services::{MemoryService, SemanticService, ServiceError};
use hippocampus::storage::Storage;
use hippocampus::storage::sqlite::SqliteStorage;
use serde_json::{Value, json};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};
use tempfile::TempDir;

const ZERO: &str = "0000000000000.00000";

struct Fixture {
    svc: MemoryService,
    storage: Arc<dyn Storage>,
    pool: SqlitePool,
    _dir: TempDir,
}

async fn fixture() -> Fixture {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("data").join("h.db");
    let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&path).await.unwrap());
    let svc = MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let pool = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    Fixture {
        svc,
        storage,
        pool,
        _dir: dir,
    }
}

fn input(section: &str, content: &str, base_rev: &str) -> UpdatePersonaInput {
    UpdatePersonaInput {
        section: section.into(),
        content: content.into(),
        base_rev: base_rev.into(),
    }
}

async fn update(f: &Fixture, section: &str, content: &str, base: &str) -> PersonaOutcome {
    f.svc
        .update_persona(input(section, content, base), "claude-code")
        .await
        .unwrap()
}

fn rev_of(o: &PersonaOutcome) -> String {
    match o {
        PersonaOutcome::Written { rev, .. } | PersonaOutcome::Unchanged { rev, .. } => rev.clone(),
        PersonaOutcome::Conflict { rev, .. } => rev.clone(),
    }
}

async fn change_count(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM changes")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn rejected(
    f: &Fixture,
    section: &str,
    content: &str,
    base: &str,
) -> Vec<(String, ErrorCode)> {
    let err = f
        .svc
        .update_persona(input(section, content, base), "claude-code")
        .await
        .unwrap_err();
    assert_eq!(change_count(&f.pool).await, 0);
    match err {
        ServiceError::Invalid(v) => v.into_iter().map(|e| (e.path, e.code)).collect(),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn first_write_stores_row_and_one_change() {
    let f = fixture().await;
    let out = update(
        &f,
        "identity",
        "Software engineer who values calm routines.",
        ZERO,
    )
    .await;
    let PersonaOutcome::Written { section, rev } = &out else {
        panic!("{out:?}")
    };
    assert_eq!(*section, PersonaSection::Identity);
    let row = f
        .storage
        .persona_section(PersonaSection::Identity)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.content, "Software engineer who values calm routines.");
    assert_eq!(row.updated_by, "claude-code");
    assert_eq!(row.rev.encode(), *rev);
    let rows: Vec<(String, String, Vec<u8>, String, String)> =
        sqlx::query_as("SELECT entity, op, entity_id, hlc, payload FROM changes")
            .fetch_all(&f.pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), 1);
    let (entity, op, id, hlc, payload) = &rows[0];
    assert_eq!((entity.as_str(), op.as_str()), ("persona", "set"));
    assert_eq!(
        id.as_slice(),
        persona_id(PersonaSection::Identity).as_bytes()
    );
    assert_eq!(hlc, rev);
    let p: Value = serde_json::from_str(payload).unwrap();
    assert_eq!(p["content"], "Software engineer who values calm routines.");
    assert_eq!(p["client"], "claude-code");
    assert_eq!(p["base_rev"], ZERO);
}

#[tokio::test]
async fn stale_base_with_new_text_conflicts_and_writes_nothing() {
    let f = fixture().await;
    let first = update(&f, "identity", "First text.", ZERO).await;
    let r1 = rev_of(&first);
    let gen_before = f.storage.commit_generation();
    let out = update(&f, "identity", "Different text.", ZERO).await;
    assert_eq!(
        out,
        PersonaOutcome::Conflict {
            section: PersonaSection::Identity,
            base_rev: ZERO.into(),
            rev: r1,
            content: Some("First text.".into()),
        }
    );
    assert_eq!(change_count(&f.pool).await, 1);
    assert_eq!(f.storage.commit_generation(), gen_before);
}

#[tokio::test]
async fn current_base_writes_with_newer_rev() {
    let f = fixture().await;
    let r1 = rev_of(&update(&f, "tastes_likes", "Likes tea.", ZERO).await);
    let out = update(&f, "tastes_likes", "Likes tea and hiking.", &r1).await;
    assert!(matches!(out, PersonaOutcome::Written { .. }));
    let r2 = Hlc::parse(&rev_of(&out)).unwrap();
    assert!(r2 > Hlc::parse(&r1).unwrap());
    assert_eq!(change_count(&f.pool).await, 2);
}

#[tokio::test]
async fn same_content_is_unchanged_even_with_stale_base() {
    let f = fixture().await;
    let r1 = rev_of(&update(&f, "identity", "Same text.", ZERO).await);
    let gen_before = f.storage.commit_generation();
    for base in [r1.as_str(), ZERO] {
        let out = update(&f, "identity", "Same text.", base).await;
        assert_eq!(
            out,
            PersonaOutcome::Unchanged {
                section: PersonaSection::Identity,
                rev: r1.clone()
            }
        );
    }
    assert_eq!(change_count(&f.pool).await, 1);
    assert_eq!(f.storage.commit_generation(), gen_before);
}

#[tokio::test]
async fn content_is_normalized_before_compare() {
    let f = fixture().await;
    update(&f, " Identity ", "a\r\nb  ", ZERO).await;
    let row = f
        .storage
        .persona_section(PersonaSection::Identity)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.content, "a\nb");
    let out = update(&f, "identity", "a\nb", ZERO).await;
    assert!(matches!(out, PersonaOutcome::Unchanged { .. }));
}

#[tokio::test]
async fn rejections_write_nothing() {
    let f = fixture().await;
    let sect = |c| ("section".to_owned(), c);
    let cont = |c| ("content".to_owned(), c);
    let base = |c| ("base_rev".to_owned(), c);
    assert_eq!(
        rejected(&f, "profile", "Text.", ZERO).await,
        [sect(ErrorCode::UserOnly)]
    );
    assert_eq!(
        rejected(&f, "mood", "Text.", ZERO).await,
        [sect(ErrorCode::UnknownSection)]
    );
    assert_eq!(
        rejected(&f, "identity", &"a".repeat(1_501), ZERO).await,
        [cont(ErrorCode::TooLong)]
    );
    assert_eq!(
        rejected(&f, "identity", " \n ", ZERO).await,
        [cont(ErrorCode::Empty)]
    );
    for bad in ["abc", "0"] {
        assert_eq!(
            rejected(&f, "identity", "Text.", bad).await,
            [base(ErrorCode::InvalidValue)]
        );
    }
    assert_eq!(
        rejected(&f, "mood", "", "abc").await,
        [
            sect(ErrorCode::UnknownSection),
            cont(ErrorCode::Empty),
            base(ErrorCode::InvalidValue)
        ]
    );
    let err = f
        .svc
        .update_persona(input("identity", &"a".repeat(1_501), ZERO), "c")
        .await
        .unwrap_err();
    let ServiceError::Invalid(v) = err else {
        panic!()
    };
    assert!(v[0].message.contains("condense"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writers_with_same_base_yield_one_winner() {
    let f = Arc::new(fixture().await);
    let tasks: Vec<_> = (0..16)
        .map(|i| {
            let f = f.clone();
            tokio::spawn(async move {
                f.svc
                    .update_persona(input("identity", &format!("Variant {i}."), ZERO), "c")
                    .await
                    .unwrap()
            })
        })
        .collect();
    let mut written = 0;
    let mut conflicts = 0;
    for t in tasks {
        match t.await.unwrap() {
            PersonaOutcome::Written { .. } => written += 1,
            PersonaOutcome::Conflict { .. } => conflicts += 1,
            PersonaOutcome::Unchanged { .. } => panic!("distinct contents"),
        }
    }
    assert_eq!((written, conflicts), (1, 15));
    assert_eq!(change_count(&f.pool).await, 1);
}

#[tokio::test]
async fn brief_on_empty_db() {
    let f = fixture().await;
    let b = f.svc.brief().await.unwrap();
    assert_eq!(b.sections.len(), 5);
    assert!(
        b.sections
            .iter()
            .all(|s| s.rev == ZERO && s.content.is_none())
    );
    assert!(
        b.sections
            .iter()
            .all(|s| s.section != PersonaSection::Profile)
    );
    assert!(b.profile.is_none() && b.self_node.is_none() && b.terms.is_empty());
    assert_eq!((b.nodes, b.docs), (0, 0));
}

#[tokio::test]
async fn brief_with_data() {
    let f = fixture().await;
    let remember: RememberInput = serde_json::from_value(json!({
        "text": "Spent the afternoon planning the week.",
        "entities": [
            {"type": "Self", "name": "Me", "summary": "The user."},
            {"type": "Term", "name": "Deep work", "aliases": ["focus block"], "summary": "Quiet hours."},
            {"type": "Term", "name": "Anchor", "aliases": ["a1", "a2"]},
            {"type": "Person", "name": "Ana Ruiz"}
        ]
    }))
    .unwrap();
    f.svc.remember(remember, "claude-code").await.unwrap();
    let r1 = rev_of(&update(&f, "identity", "Engineer.", ZERO).await);
    sqlx::query(
        "INSERT INTO persona (key, content, updated_by, updated_hlc) \
         VALUES ('profile', 'Born far away.', 'user', '0000000000001.00000')",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    let b = f.svc.brief().await.unwrap();
    assert_eq!(b.profile.as_deref(), Some("Born far away."));
    let me = b.self_node.unwrap();
    assert_eq!(
        (me.name.as_str(), me.summary.as_deref()),
        ("Me", Some("The user."))
    );
    assert!(!me.handle.is_empty());
    let names: Vec<_> = b.terms.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Anchor", "Deep work"]);
    assert_eq!(b.terms[0].aliases, ["a1", "a2"]);
    assert_eq!(b.terms[1].summary.as_deref(), Some("Quiet hours."));
    let id = &b.sections[0];
    assert_eq!(id.section, PersonaSection::Identity);
    assert_eq!(
        (id.rev.as_str(), id.content.as_deref()),
        (r1.as_str(), Some("Engineer."))
    );
    assert!(b.sections[1..].iter().all(|s| s.content.is_none()));
    assert_eq!((b.nodes, b.docs), (4, 1));
}

async fn say(f: &Fixture, text: &str, entity: Value) {
    let input: RememberInput =
        serde_json::from_value(json!({"text": text, "author": "user", "entities": [entity]}))
            .unwrap();
    f.svc.remember(input, "claude-code").await.unwrap();
}

/// Moves a thread and the document with `text` into the past.
async fn backdate(f: &Fixture, name: &str, text: &str, days: i64) {
    let ago = days * 86_400_000;
    for (sql, key) in [
        (
            "UPDATE nodes SET created_at = created_at - ?1 WHERE name = ?2",
            name,
        ),
        (
            "UPDATE documents SET created_at = created_at - ?1 WHERE text = ?2",
            text,
        ),
    ] {
        sqlx::query(sql)
            .bind(ago)
            .bind(key)
            .execute(&f.pool)
            .await
            .unwrap();
    }
}

async fn dated_threads(f: &Fixture) -> Vec<(String, String)> {
    let brief = f.svc.brief().await.unwrap();
    assert!(brief.threads.iter().all(|t| t.handle.starts_with("n:")));
    brief
        .threads
        .into_iter()
        .map(|t| (t.name, t.last_news))
        .collect()
}

#[tokio::test]
async fn confirming_an_old_thread_dates_it_and_moves_it_to_the_top() {
    let f = fixture().await;
    let (old, newer) = ("The shed roof leaks.", "The choir has no director.");
    say(&f, old, json!({"type": "OpenThread", "name": "Shed roof"})).await;
    say(&f, newer, json!({"type": "OpenThread", "name": "Choir"})).await;
    backdate(&f, "Shed roof", old, 90).await;
    backdate(&f, "Choir", newer, 30).await;
    let before = dated_threads(&f).await;
    assert_eq!(
        (before[0].0.as_str(), before[1].0.as_str()),
        ("Choir", "Shed roof")
    );

    sqlx::query("UPDATE nodes SET updated_at = updated_at + 8640000000")
        .execute(&f.pool)
        .await
        .unwrap();
    assert_eq!(dated_threads(&f).await, before);

    let confirm = json!({"type": "OpenThread", "name": "Shed roof", "status": "open"});
    say(&f, old, confirm).await;
    let stated: i64 =
        sqlx::query_scalar("SELECT thread_stated_at FROM nodes WHERE name = 'Shed roof'")
            .fetch_one(&f.pool)
            .await
            .unwrap();
    let after = dated_threads(&f).await;
    assert_eq!(after[0], ("Shed roof".to_owned(), utc_day(stated)));
    assert_eq!(after[1], before[0]);
    assert_eq!(f.svc.brief().await.unwrap().docs, 2);
}

fn read_input(handle: &str) -> ReadInput {
    ReadInput {
        handle: handle.into(),
        offset: None,
    }
}

#[tokio::test]
async fn read_persona_returns_page_with_content_and_rev() {
    let f = fixture().await;
    let rev = rev_of(&update(&f, "identity", "Engineer.", ZERO).await);
    let want = ReadOutput::Persona(PersonaPage {
        section: PersonaSection::Identity,
        rev,
        content: Some("Engineer.".into()),
    });
    assert_eq!(f.svc.read(read_input("p:identity")).await.unwrap(), want);
    assert_eq!(f.svc.read(read_input("P:Identity ")).await.unwrap(), want);
}

#[tokio::test]
async fn read_persona_unset_and_profile_pages() {
    let f = fixture().await;
    let empty = f.svc.read(read_input("p:tastes_likes")).await.unwrap();
    assert_eq!(
        empty,
        ReadOutput::Persona(PersonaPage {
            section: PersonaSection::TastesLikes,
            rev: ZERO.into(),
            content: None,
        })
    );
    sqlx::query(
        "INSERT INTO persona (key, content, updated_by, updated_hlc) \
         VALUES ('profile', 'Born far away.', 'user', '0000000000001.00000')",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    let ReadOutput::Persona(page) = f.svc.read(read_input("p:profile")).await.unwrap() else {
        panic!("expected persona page");
    };
    assert_eq!(page.content.as_deref(), Some("Born far away."));
}

#[tokio::test]
async fn read_unknown_persona_section_is_rejected_at_handle() {
    let f = fixture().await;
    let Err(ServiceError::Invalid(issues)) = f.svc.read(read_input("p:mood")).await else {
        panic!("expected invalid");
    };
    assert_eq!(issues.len(), 1);
    assert_eq!(
        (issues[0].path.as_str(), issues[0].code),
        ("handle", ErrorCode::UnknownSection)
    );
}

const PROFILE: &str = "Invented profile: likes kites.";

fn profile_in(content: &str, base_rev: &str) -> ProfileWrite {
    ProfileWrite {
        v: PROFILE_V,
        content: content.into(),
        base_rev: base_rev.into(),
    }
}

async fn write_profile(f: &Fixture, content: &str, base: &str) -> ProfileResponse {
    f.svc
        .write_profile(profile_in(content, base))
        .await
        .unwrap()
}

async fn profile_rejected(f: &Fixture, content: &str) -> ErrorCode {
    let err = f
        .svc
        .write_profile(profile_in(content, ZERO))
        .await
        .unwrap_err();
    assert_eq!(change_count(&f.pool).await, 0);
    match err {
        ServiceError::Invalid(v) => v[0].code,
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn write_profile_round_trip() {
    let f = fixture().await;
    let empty = f.svc.profile().await.unwrap();
    assert_eq!((empty.rev.as_str(), empty.content), (ZERO, None));
    let ProfileResponse::Written { rev } = write_profile(&f, PROFILE, ZERO).await else {
        panic!("expected written");
    };
    let view = f.svc.profile().await.unwrap();
    assert_eq!((view.rev, view.content.as_deref()), (rev, Some(PROFILE)));
    assert_eq!(change_count(&f.pool).await, 1);
    let client: String = sqlx::query_scalar("SELECT updated_by FROM persona WHERE key = 'profile'")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(client, "cli");
}

#[tokio::test]
async fn write_profile_unchanged() {
    let f = fixture().await;
    let ProfileResponse::Written { rev } = write_profile(&f, PROFILE, ZERO).await else {
        panic!("expected written");
    };
    let again = write_profile(&f, &format!("{PROFILE}\n"), &rev).await;
    assert_eq!(again, ProfileResponse::Unchanged { rev });
    assert_eq!(change_count(&f.pool).await, 1);
}

#[tokio::test]
async fn write_profile_conflict_returns_current() {
    let f = fixture().await;
    let ProfileResponse::Written { rev } = write_profile(&f, PROFILE, ZERO).await else {
        panic!("expected written");
    };
    let other = write_profile(&f, "Invented profile: collects stamps.", ZERO).await;
    assert_eq!(
        other,
        ProfileResponse::Conflict {
            rev,
            content: Some(PROFILE.into())
        }
    );
    assert_eq!(change_count(&f.pool).await, 1);
}

#[tokio::test]
async fn write_profile_too_long_rejected() {
    let f = fixture().await;
    assert_eq!(
        profile_rejected(&f, &"a".repeat(1_501)).await,
        ErrorCode::TooLong
    );
}

#[tokio::test]
async fn write_profile_empty_rejected() {
    let f = fixture().await;
    assert_eq!(profile_rejected(&f, " \n ").await, ErrorCode::Empty);
}

#[tokio::test]
async fn agent_still_refused_profile() {
    let f = fixture().await;
    let errs = rejected(&f, "profile", PROFILE, ZERO).await;
    assert_eq!(errs, [("section".to_owned(), ErrorCode::UserOnly)]);
}
