use hippocampus::recall::{EMBEDDING_DIM, EmbedKind, EmbeddingEngine, ModelManager};

fn engine() -> EmbeddingEngine {
    let dir = std::env::var("HIPPOCAMPUS_MODEL_DIR").expect("HIPPOCAMPUS_MODEL_DIR must be set");
    let paths = ModelManager::new(dir).verify().expect("model files verify");
    EmbeddingEngine::load(&paths).expect("engine loads")
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[test]
#[ignore]
fn vectors_have_dim_and_unit_norm() {
    let vectors = engine()
        .embed(
            EmbedKind::Passage,
            &["the garden needs water", "hola mundo"],
        )
        .unwrap();
    assert_eq!(vectors.len(), 2);
    for v in vectors {
        assert_eq!(v.len(), EMBEDDING_DIM);
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-4, "norm {norm}");
    }
}

#[test]
#[ignore]
fn query_and_passage_differ() {
    let e = engine();
    let q = e.embed(EmbedKind::Query, &["blue bicycle"]).unwrap();
    let p = e.embed(EmbedKind::Passage, &["blue bicycle"]).unwrap();
    assert!(cosine(&q[0], &p[0]) < 0.9999);
}

#[test]
#[ignore]
fn batch_equals_single() {
    let e = engine();
    let short = "short text";
    let long = "a much longer invented sentence about gardens and rain ".repeat(20);
    let batched = e.embed(EmbedKind::Passage, &[short, &long]).unwrap();
    let single = e.embed(EmbedKind::Passage, &[short]).unwrap();
    let sim = cosine(&batched[0], &single[0]);
    assert!(sim >= 0.9999, "cosine {sim}");
}

#[test]
#[ignore]
fn text_over_max_tokens_embeds() {
    let long = "invented words about orchards and rivers ".repeat(300);
    let vectors = engine().embed(EmbedKind::Passage, &[&long]).unwrap();
    assert_eq!(vectors[0].len(), EMBEDDING_DIM);
}

#[test]
#[ignore]
fn paraphrase_scores_above_unrelated() {
    let e = engine();
    let v = e
        .embed(
            EmbedKind::Passage,
            &[
                "The cat sleeps on the sofa all afternoon.",
                "El gato duerme en el sofa toda la tarde.",
                "Quarterly tax filings are due next month.",
            ],
        )
        .unwrap();
    assert!(cosine(&v[0], &v[1]) > cosine(&v[0], &v[2]));
}

#[test]
#[ignore]
fn empty_input_returns_empty_output() {
    assert!(engine().embed(EmbedKind::Query, &[]).unwrap().is_empty());
}
