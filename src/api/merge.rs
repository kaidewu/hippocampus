use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};

use super::link::error_response;
use crate::domain::ErrorCode;
use crate::schemas::MergeRequest;
use crate::services::{MemoryService, ServiceError};

const MERGE_BODY_LIMIT: usize = 4096;

pub fn routes(memory: Arc<MemoryService>) -> Router {
    Router::new()
        .route("/v1/merge", post(merge))
        .layer(DefaultBodyLimit::max(MERGE_BODY_LIMIT))
        .with_state(memory)
}

pub(super) fn status_of(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::UnknownHandle => StatusCode::NOT_FOUND,
        ErrorCode::Forgotten => StatusCode::GONE,
        ErrorCode::Changed => StatusCode::CONFLICT,
        ErrorCode::Unsupported => StatusCode::UNPROCESSABLE_ENTITY,
        _ => StatusCode::BAD_REQUEST,
    }
}

pub(super) fn bad_body(rejection: &JsonRejection) -> Response {
    let status = if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
        StatusCode::PAYLOAD_TOO_LARGE
    } else {
        StatusCode::BAD_REQUEST
    };
    error_response(status, "invalid", None)
}

pub(super) fn failure(error: ServiceError, status_of: fn(ErrorCode) -> StatusCode) -> Response {
    match error {
        ServiceError::Invalid(issues) => {
            let code = issues
                .first()
                .map_or(ErrorCode::InvalidValue, |issue| issue.code);
            error_response(status_of(code), code.as_str(), None)
        }
        e @ ServiceError::Storage(_) => {
            e.to_tool_error();
            error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None)
        }
    }
}

async fn merge(
    State(memory): State<Arc<MemoryService>>,
    request: Result<Json<MergeRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(json) => json,
        Err(rejection) => return bad_body(&rejection),
    };
    match memory.merge(request).await {
        Ok(response) => Json(response).into_response(),
        Err(e) => failure(e, status_of),
    }
}
