use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};

use super::link::error_response;
use crate::domain::ErrorCode;
use crate::schemas::{ForgetConversationRequest, ForgetRequest};
use crate::services::{MemoryService, ServiceError};

const FORGET_BODY_LIMIT: usize = 4096;

pub fn routes(memory: Arc<MemoryService>) -> Router {
    Router::new()
        .route("/v1/forget", post(forget))
        .route("/v1/forget/conversation", post(forget_conversation))
        .layer(DefaultBodyLimit::max(FORGET_BODY_LIMIT))
        .with_state(memory)
}

fn status_of(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::UnknownHandle => StatusCode::NOT_FOUND,
        ErrorCode::Forgotten => StatusCode::GONE,
        ErrorCode::Changed => StatusCode::CONFLICT,
        ErrorCode::Unsupported => StatusCode::UNPROCESSABLE_ENTITY,
        _ => StatusCode::BAD_REQUEST,
    }
}

async fn forget(
    State(memory): State<Arc<MemoryService>>,
    request: Result<Json<ForgetRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(json) => json,
        Err(rejection) => return rejected(rejection),
    };
    match memory.forget(request).await {
        Ok(response) => Json(response).into_response(),
        Err(ServiceError::Invalid(issues)) => {
            let code = issues
                .first()
                .map_or(ErrorCode::InvalidValue, |issue| issue.code);
            error_response(status_of(code), code.as_str(), None)
        }
        Err(e @ ServiceError::Storage(_)) => {
            e.to_tool_error();
            error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None)
        }
    }
}

async fn forget_conversation(
    State(memory): State<Arc<MemoryService>>,
    request: Result<Json<ForgetConversationRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(json) => json,
        Err(rejection) => return rejected(rejection),
    };
    match memory.forget_conversation(request).await {
        Ok(response) => Json(response).into_response(),
        Err(ServiceError::Invalid(issues)) => {
            let code = issues
                .first()
                .map_or(ErrorCode::InvalidValue, |issue| issue.code);
            error_response(status_of(code), code.as_str(), None)
        }
        Err(e @ ServiceError::Storage(_)) => {
            e.to_tool_error();
            error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None)
        }
    }
}

fn rejected(rejection: JsonRejection) -> Response {
    let status = if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
        StatusCode::PAYLOAD_TOO_LARGE
    } else {
        StatusCode::BAD_REQUEST
    };
    error_response(status, "invalid", None)
}
