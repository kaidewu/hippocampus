use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};

use super::merge::{bad_body, failure, status_of};
use crate::schemas::DismissRequest;
use crate::services::MemoryService;

const DISMISS_BODY_LIMIT: usize = 4096;

pub fn routes(memory: Arc<MemoryService>) -> Router {
    Router::new()
        .route("/v1/persona/losers", get(losers))
        .route(
            "/v1/persona/losers/dismiss",
            post(dismiss).layer(DefaultBodyLimit::max(DISMISS_BODY_LIMIT)),
        )
        .with_state(memory)
}

async fn losers(State(memory): State<Arc<MemoryService>>) -> Response {
    match memory.losers_view().await {
        Ok(view) => Json(view).into_response(),
        Err(e) => failure(e, status_of),
    }
}

async fn dismiss(
    State(memory): State<Arc<MemoryService>>,
    request: Result<Json<DismissRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(json) => json,
        Err(rejection) => return bad_body(&rejection),
    };
    match memory.dismiss_loser(request).await {
        Ok(response) => Json(response).into_response(),
        Err(e) => failure(e, status_of),
    }
}
