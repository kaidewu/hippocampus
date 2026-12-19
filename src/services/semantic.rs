use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use uuid::Uuid;

use crate::recall::vectors::VectorSet;
use crate::recall::{EmbedKind, EmbeddingEngine, EmbeddingError};
use crate::schemas::SemanticState;
use crate::storage::{OwnerVectors, Storage, StorageError};

#[derive(Debug, thiserror::Error)]
pub enum SemanticError {
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Embedding(#[from] EmbeddingError),
    #[error("embedding task failed")]
    Join(#[from] tokio::task::JoinError),
}

impl SemanticError {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Storage(_) => "storage",
            Self::Embedding(_) => "embedding",
            Self::Join(_) => "join",
        }
    }
}

pub struct SemanticService {
    engine: Option<Arc<EmbeddingEngine>>,
    vectors: RwLock<Arc<VectorSet>>,
    ready: AtomicBool,
}

impl SemanticService {
    pub fn off() -> Self {
        Self {
            engine: None,
            vectors: RwLock::new(Arc::new(VectorSet::default())),
            ready: AtomicBool::new(false),
        }
    }

    pub async fn open(
        storage: &dyn Storage,
        engine: Option<Arc<EmbeddingEngine>>,
        version: &str,
    ) -> Result<Self, StorageError> {
        let set = match engine {
            Some(_) => VectorSet::from_rows(storage.load_embeddings(version).await?),
            None => VectorSet::default(),
        };
        Ok(Self {
            engine,
            vectors: RwLock::new(Arc::new(set)),
            ready: AtomicBool::new(false),
        })
    }

    pub fn state(&self) -> SemanticState {
        match (&self.engine, self.ready.load(Ordering::Acquire)) {
            (None, _) => SemanticState::Off,
            (Some(_), false) => SemanticState::Pending,
            (Some(_), true) => SemanticState::On,
        }
    }

    pub fn vectors(&self) -> Arc<VectorSet> {
        self.vectors
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub async fn embed(
        &self,
        kind: EmbedKind,
        texts: Vec<String>,
    ) -> Result<Option<Vec<Vec<f32>>>, SemanticError> {
        let Some(engine) = self.engine.clone() else {
            return Ok(None);
        };
        let vectors = tokio::task::spawn_blocking(move || {
            let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
            engine.embed(kind, &refs)
        })
        .await??;
        Ok(Some(vectors))
    }

    pub(super) fn apply(&self, put: Vec<OwnerVectors>, drop: &[Uuid]) {
        let mut guard = self.vectors.write().unwrap_or_else(PoisonError::into_inner);
        let next = guard.apply(put, drop);
        *guard = Arc::new(next);
    }

    pub(super) fn mark_ready(&self) {
        self.ready.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_has_no_vectors() {
        let s = SemanticService::off();
        assert_eq!(s.state(), SemanticState::Off);
        assert_eq!(s.vectors().len(), (0, 0));
    }

    #[tokio::test]
    async fn embed_is_none_when_off() {
        let got = SemanticService::off()
            .embed(EmbedKind::Query, vec!["x".into()])
            .await;
        assert!(matches!(got, Ok(None)));
    }
}
