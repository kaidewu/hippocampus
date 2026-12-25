use crate::common;

use std::sync::Arc;

use common::web::{get, login, same_origin, web_request};
use common::{TestCloud, both_clouds};
use hippocampus::domain::{Hlc, PersonaSection};
use hippocampus::schemas::{PersonaOutcome, UpdatePersonaInput};
use hippocampus::services::{MemoryService, SemanticService};
use hippocampus::storage::PersonaRow;
use serde_json::{Value, json};

const SECTIONS: [&str; 6] = [
    "profile",
    "identity",
    "ideology_values",
    "tastes_likes",
    "dislikes_boundaries",
    "communication_patterns",
];

async fn seed(cloud: &TestCloud, section: PersonaSection, content: &str, by: &str, ms: u64) {
    let mut tx = cloud.storage.begin_write().await.unwrap();
    tx.put_persona(&PersonaRow {
        section,
        content: content.to_owned(),
        updated_by: by.to_owned(),
        rev: Hlc { ms, counter: 0 },
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

async fn read(cloud: &TestCloud, cookie: &str) -> Value {
    let reply = get(cloud.addr, "/api/persona", Some(cookie)).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.header("cache-control"), Some("no-store"));
    serde_json::from_slice(&reply.body).unwrap()
}

fn entry(section: &str, content: Option<&str>, by: Option<&str>, at: Option<u64>) -> Value {
    json!({"section": section, "content": content, "updated_by": by, "updated_at": at})
}

fn empty() -> Vec<Value> {
    SECTIONS.map(|s| entry(s, None, None, None)).to_vec()
}

async fn persona_requires_session(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    seed(&cloud, PersonaSection::Identity, "Invented text.", "cli", 7).await;
    let (name, _) = cookie.split_once('=').unwrap();
    let unknown = format!("{name}=unknown");
    let origin = same_origin(cloud.addr);
    let out = web_request(
        cloud.addr,
        "DELETE",
        "/api/session",
        Some(&cookie),
        Some(&origin),
        None,
        None,
    )
    .await;
    assert_eq!(out.status, 204);
    for session in [None, Some(unknown.as_str()), Some(cookie.as_str())] {
        let reply = get(cloud.addr, "/api/persona", session).await;
        assert_eq!(reply.status, 401);
        assert_eq!(reply.error().error, "unauthorized");
        assert!(!reply.text().contains("sections"));
        assert!(!reply.text().contains("Invented"));
    }
}
both_clouds!(
    persona_requires_session,
    persona_requires_session_sqlite,
    persona_requires_session_pg
);

async fn persona_nothing_stored(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    assert_eq!(read(&cloud, &cookie).await, json!({"sections": empty()}));
}
both_clouds!(
    persona_nothing_stored,
    persona_nothing_stored_sqlite,
    persona_nothing_stored_pg
);

async fn persona_mixed_attribution(cloud: TestCloud) {
    use PersonaSection as S;
    let cookie = login(&cloud).await;
    let lines = "First invented line.\n\nSecond invented line.  ";
    seed(&cloud, S::Profile, lines, "cli", 1_000).await;
    seed(&cloud, S::Identity, "Invented identity.", "agent-k", 2_000).await;
    seed(
        &cloud,
        S::IdeologyValues,
        "Invented value.",
        "unknown",
        3_000,
    )
    .await;
    seed(&cloud, S::TastesLikes, "Invented taste.", "atlas", 0).await;
    seed(&cloud, S::DislikesBoundaries, " \n\t", "atlas", 5_000).await;
    let expected = json!({"sections": [
        entry("profile", Some(lines), Some("cli"), Some(1_000)),
        entry("identity", Some("Invented identity."), Some("agent-k"), Some(2_000)),
        entry("ideology_values", Some("Invented value."), None, Some(3_000)),
        entry("tastes_likes", Some("Invented taste."), Some("atlas"), None),
        entry("dislikes_boundaries", None, Some("atlas"), Some(5_000)),
        entry("communication_patterns", None, None, None),
    ]});
    assert_eq!(read(&cloud, &cookie).await, expected);
}
both_clouds!(
    persona_mixed_attribution,
    persona_mixed_attribution_sqlite,
    persona_mixed_attribution_pg
);

async fn persona_agent_write(cloud: TestCloud) {
    let cookie = login(&cloud).await;
    let memory = MemoryService::open(cloud.storage.clone(), Arc::new(SemanticService::off()))
        .await
        .unwrap();
    let input = UpdatePersonaInput {
        section: "identity".to_owned(),
        content: "An invented gardener who keeps a notebook.".to_owned(),
        base_rev: Hlc::ZERO.encode(),
    };
    let outcome = memory.update_persona(input, "invented-cli").await.unwrap();
    let PersonaOutcome::Written { rev, .. } = outcome else {
        panic!("not written: {outcome:?}");
    };
    let mut expected = empty();
    expected[1] = entry(
        "identity",
        Some("An invented gardener who keeps a notebook."),
        Some("invented-cli"),
        Some(Hlc::parse(&rev).unwrap().ms),
    );
    assert_eq!(read(&cloud, &cookie).await, json!({"sections": expected}));
}
both_clouds!(
    persona_agent_write,
    persona_agent_write_sqlite,
    persona_agent_write_pg
);
