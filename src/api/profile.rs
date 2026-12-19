use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};

use super::merge::{bad_body, failure};
use crate::domain::ErrorCode;
use crate::schemas::ProfileWrite;
use crate::services::MemoryService;

const PROFILE_BODY_LIMIT: usize = 16 * 1024;

pub fn routes(memory: Arc<MemoryService>) -> Router {
    Router::new()
        .route("/v1/profile", get(read).put(write))
        .layer(DefaultBodyLimit::max(PROFILE_BODY_LIMIT))
        .with_state(memory)
}

fn status_of(_: ErrorCode) -> StatusCode {
    StatusCode::UNPROCESSABLE_ENTITY
}

async fn read(State(memory): State<Arc<MemoryService>>) -> Response {
    match memory.profile().await {
        Ok(view) => Json(view).into_response(),
        Err(e) => failure(e, status_of),
    }
}

async fn write(
    State(memory): State<Arc<MemoryService>>,
    request: Result<Json<ProfileWrite>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(json) => json,
        Err(rejection) => return bad_body(&rejection),
    };
    match memory.write_profile(request).await {
        Ok(response) => Json(response).into_response(),
        Err(e) => failure(e, status_of),
    }
}
