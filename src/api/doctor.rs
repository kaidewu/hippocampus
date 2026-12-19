use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};

use super::merge::failure;
use crate::domain::ErrorCode;
use crate::services::MemoryService;

pub fn routes(memory: Arc<MemoryService>) -> Router {
    Router::new()
        .route("/v1/doctor", get(report))
        .with_state(memory)
}

fn status_of(_: ErrorCode) -> StatusCode {
    StatusCode::BAD_REQUEST
}

async fn report(State(memory): State<Arc<MemoryService>>) -> Response {
    match memory.doctor_report().await {
        Ok(report) => Json(report).into_response(),
        Err(e) => failure(e, status_of),
    }
}
