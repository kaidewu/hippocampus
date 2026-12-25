use hippocampus::recall::{E5_SMALL_INT8, EMBEDDING_DIM, EmbedKind, EmbeddingEngine, ModelManager};
use serde::Deserialize;

const BATCH: usize = 16;
const DEFAULT_MIN_COSINE: f32 = 0.999;
const CROSS_PLATFORM_MIN_COSINE: f32 = 0.99;
const COMMITTED_FIXTURE: &str = include_str!("../fixtures/embedding_reference.json");

#[derive(Deserialize)]
struct Fixture {
    model: FixtureModel,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct FixtureModel {
    sha256: String,
}

#[derive(Deserialize)]
struct Case {
    kind: String,
    text: String,
    vector: Vec<f32>,
}

fn kind_of(name: &str) -> EmbedKind {
    match name {
        "query" => EmbedKind::Query,
        "passage" => EmbedKind::Passage,
        other => panic!("unknown kind {other}"),
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn min_cosine() -> f32 {
    std::env::var("HIPPOCAMPUS_PARITY_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_MIN_COSINE)
}

fn check_parity(fixture_json: &str, min_cosine: f32) {
    let dir = std::env::var("HIPPOCAMPUS_MODEL_DIR").expect("HIPPOCAMPUS_MODEL_DIR must be set");
    let paths = ModelManager::new(dir).verify().expect("model files verify");
    let engine = EmbeddingEngine::load(&paths).expect("engine loads");
    let fixture: Fixture = serde_json::from_str(fixture_json).unwrap();
    assert_eq!(fixture.model.sha256, E5_SMALL_INT8.model.sha256);
    assert_eq!(fixture.cases.len(), 50);
    for kind in ["query", "passage"] {
        assert!(
            fixture.cases.iter().any(|c| c.kind == kind),
            "no {kind} case"
        );
    }
    assert!(
        fixture
            .cases
            .iter()
            .all(|c| c.vector.len() == EMBEDDING_DIM)
    );

    let mut scored = Vec::new();
    for kind in ["query", "passage"] {
        let group: Vec<&Case> = fixture.cases.iter().filter(|c| c.kind == kind).collect();
        for chunk in group.chunks(BATCH) {
            let texts: Vec<&str> = chunk.iter().map(|c| c.text.as_str()).collect();
            let vectors = engine.embed(kind_of(kind), &texts).unwrap();
            for (case, vector) in chunk.iter().zip(&vectors) {
                scored.push((cosine(vector, &case.vector), kind, case.text.as_str()));
            }
        }
    }

    let min = scored.iter().map(|s| s.0).fold(f32::MAX, f32::min);
    println!("min parity cosine: {min}");
    for (cos, kind, text) in &scored {
        println!(
            "{cos:.6} {kind} {}",
            text.chars().take(24).collect::<String>()
        );
    }
    let failing: Vec<_> = scored.iter().filter(|s| s.0 < min_cosine).collect();
    assert!(
        failing.is_empty(),
        "{} cases below {min_cosine}",
        failing.len()
    );
}

#[test]
#[ignore]
fn rust_embeddings_match_python_reference() {
    match std::env::var("HIPPOCAMPUS_PARITY_FIXTURE") {
        Ok(path) => {
            let json = std::fs::read_to_string(path).expect("parity fixture readable");
            check_parity(&json, min_cosine());
        }
        Err(_) => check_parity(COMMITTED_FIXTURE, min_cosine()),
    }
}

#[test]
#[ignore]
fn rust_embeddings_match_committed_reference_cross_platform() {
    check_parity(COMMITTED_FIXTURE, CROSS_PLATFORM_MIN_COSINE);
}
