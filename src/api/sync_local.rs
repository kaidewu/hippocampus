use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};

use super::link::error_response;
use crate::schemas::SyncStatus;
use crate::services::SyncService;
use crate::storage::{Storage, StorageError};

#[derive(Clone)]
pub struct LocalSync {
    pub service: Option<Arc<SyncService>>,
    pub storage: Arc<dyn Storage>,
}

impl LocalSync {
    async fn status(&self) -> Result<SyncStatus, StorageError> {
        match &self.service {
            Some(service) => service.status().await,
            None => Ok(SyncStatus {
                linked: false,
                url: None,
                pending: self.storage.pending_count().await?,
                cursor: self.storage.pull_cursor().await?,
                last_success_ms: None,
                last_error: None,
                next_attempt_ms: None,
                halted: false,
                blobs_missing: 0,
            }),
        }
    }
}

pub fn routes(sync: LocalSync) -> Router {
    Router::new()
        .route("/v1/sync/status", get(status))
        .route("/v1/sync/now", post(now))
        .with_state(sync)
}

fn unavailable() -> Response {
    error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None)
}

async fn status(State(sync): State<LocalSync>) -> Response {
    match sync.status().await {
        Ok(status) => Json(status).into_response(),
        Err(_) => unavailable(),
    }
}

async fn now(State(sync): State<LocalSync>) -> Response {
    let Some(service) = &sync.service else {
        return error_response(StatusCode::CONFLICT, "not_linked", None);
    };
    match service.now().await {
        Ok(response) => Json(response).into_response(),
        Err(_) => unavailable(),
    }
}
