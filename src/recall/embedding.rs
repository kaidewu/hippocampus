use std::sync::Mutex;

use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Tensor;
use tokenizers::{Tokenizer, TruncationParams};

use super::model::ModelPaths;

pub const EMBEDDING_DIM: usize = 384;
pub const MAX_TOKENS: usize = 512;
pub const QUERY_PREFIX: &str = "query: ";
pub const PASSAGE_PREFIX: &str = "passage: ";

const TOKEN_TYPE_IDS: &str = "token_type_ids";

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum EmbedKind {
    Query,
    Passage,
}

impl EmbedKind {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Query => QUERY_PREFIX,
            Self::Passage => PASSAGE_PREFIX,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EmbeddingError {
    #[error("tokenizer error")]
    Tokenizer(#[source] Box<dyn std::error::Error + Send + Sync>),
    #[error("onnx runtime error")]
    Runtime(#[from] ort::Error),
    #[error("unexpected model output shape {0:?}")]
    OutputShape(Vec<i64>),
    #[error("embedding session lock poisoned")]
    Poisoned,
}

pub struct EmbeddingEngine {
    session: Mutex<Session>,
    tokenizer: Tokenizer,
    token_type_ids: bool,
}

impl EmbeddingEngine {
    pub fn load(paths: &ModelPaths) -> Result<Self, EmbeddingError> {
        let session = Session::builder(&environment()?)?
            .with_optimization_level(GraphOptimizationLevel::All)
            .map_err(ort::Error::from)?
            .commit_from_file(&paths.model)?;
        let token_type_ids = session
            .inputs()
            .iter()
            .any(|input| input.name() == TOKEN_TYPE_IDS);

        let mut tokenizer =
            Tokenizer::from_file(&paths.tokenizer).map_err(EmbeddingError::Tokenizer)?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: MAX_TOKENS,
                ..Default::default()
            }))
            .map_err(EmbeddingError::Tokenizer)?;

        Ok(Self {
            session: Mutex::new(session),
            tokenizer,
            token_type_ids,
        })
    }

    pub fn embed(&self, kind: EmbedKind, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbeddingError> {
        texts
            .iter()
            .map(|text| self.embed_one(&format!("{}{text}", kind.prefix())))
            .collect()
    }

    fn embed_one(&self, prefixed: &str) -> Result<Vec<f32>, EmbeddingError> {
        let encoding = self
            .tokenizer
            .encode(prefixed, true)
            .map_err(EmbeddingError::Tokenizer)?;
        let seq = encoding.get_ids().len();
        let ids: Vec<i64> = encoding.get_ids().iter().map(|&id| i64::from(id)).collect();
        let mask: Vec<i64> = encoding
            .get_attention_mask()
            .iter()
            .map(|&m| i64::from(m))
            .collect();

        let shape = [1_i64, seq as i64];
        let mut inputs = ort::inputs![
            "input_ids" => Tensor::from_array((shape, ids))?,
            "attention_mask" => Tensor::from_array((shape, mask.clone()))?,
        ];
        if self.token_type_ids {
            inputs.push((
                TOKEN_TYPE_IDS.into(),
                Tensor::from_array((shape, vec![0i64; seq]))?.into(),
            ));
        }

        let mut session = self.session.lock().map_err(|_| EmbeddingError::Poisoned)?;
        let outputs = session.run(inputs)?;
        let (out_shape, hidden) = outputs[0].try_extract_tensor::<f32>()?;
        if out_shape.as_ref() != [1, seq as i64, EMBEDDING_DIM as i64] {
            return Err(EmbeddingError::OutputShape(out_shape.to_vec()));
        }

        let mut vector = mean_pool(hidden, &mask, 1, seq).remove(0);
        l2_normalize(&mut vector);
        Ok(vector)
    }
}

fn environment() -> Result<Environment, EmbeddingError> {
    static ENV: Mutex<Option<Environment>> = Mutex::new(None);
    let mut guard = ENV.lock().map_err(|_| EmbeddingError::Poisoned)?;
    if let Some(env) = guard.as_ref() {
        return Ok(env.clone());
    }
    let env = ort::init().build()?;
    *guard = Some(env.clone());
    Ok(env)
}

fn mean_pool(hidden: &[f32], mask: &[i64], batch: usize, seq: usize) -> Vec<Vec<f32>> {
    (0..batch)
        .map(|b| {
            let mut sum = vec![0f32; EMBEDDING_DIM];
            let mut count = 0f32;
            for t in 0..seq {
                if mask[b * seq + t] == 0 {
                    continue;
                }
                count += 1.0;
                let row = &hidden[(b * seq + t) * EMBEDDING_DIM..][..EMBEDDING_DIM];
                sum.iter_mut().zip(row).for_each(|(s, h)| *s += h);
            }
            let divisor = count.max(1.0);
            sum.iter_mut().for_each(|s| *s /= divisor);
            sum
        })
        .collect()
}

fn l2_normalize(v: &mut [f32]) {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        v.iter_mut().for_each(|x| *x /= norm);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mean_pool_ignores_masked_positions() {
        let mut hidden = vec![0f32; 2 * EMBEDDING_DIM];
        hidden[..EMBEDDING_DIM].fill(2.0);
        hidden[EMBEDDING_DIM..].fill(1e6);
        let pooled = mean_pool(&hidden, &[1, 0], 1, 2);
        assert_eq!(pooled.len(), 1);
        assert!(pooled[0].iter().all(|&x| (x - 2.0).abs() < 1e-6));
    }

    #[test]
    fn mean_pool_averages_unmasked_positions() {
        let mut hidden = vec![0f32; 2 * EMBEDDING_DIM];
        hidden[..EMBEDDING_DIM].fill(1.0);
        hidden[EMBEDDING_DIM..].fill(3.0);
        let pooled = mean_pool(&hidden, &[1, 1], 1, 2);
        assert!(pooled[0].iter().all(|&x| (x - 2.0).abs() < 1e-6));
    }

    #[test]
    fn l2_normalize_gives_unit_norm() {
        let mut v = vec![3.0, 4.0];
        l2_normalize(&mut v);
        assert!((v.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn l2_normalize_leaves_zero_vector() {
        let mut v = vec![0.0; 4];
        l2_normalize(&mut v);
        assert_eq!(v, vec![0.0; 4]);
    }

    #[test]
    fn prefix_matches_kind() {
        assert_eq!(EmbedKind::Query.prefix(), "query: ");
        assert_eq!(EmbedKind::Passage.prefix(), "passage: ");
    }
}
