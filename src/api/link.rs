use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::schemas::{ErrorBody, LinkRequest, LinkResponse};
use crate::services::{AuthService, LinkError};

pub fn error_response(status: StatusCode, error: &str, retry_after_secs: Option<u64>) -> Response {
    let body = ErrorBody {
        error: error.to_owned(),
        retry_after_secs,
    };
    let mut response = (status, Json(body)).into_response();
    if status == StatusCode::UNAUTHORIZED {
        response
            .headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    }
    if let Some(secs) = retry_after_secs {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from(secs));
    }
    response
}

pub async fn link(
    State(auth): State<Arc<AuthService>>,
    request: Result<Json<LinkRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(json) => json,
        Err(rejection) => {
            let status = if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::BAD_REQUEST
            };
            return error_response(status, "invalid", None);
        }
    };
    match auth.link(&request.password, &request.name).await {
        Ok(issued) => {
            tracing::info!(token_id = %issued.token_id, "device linked");
            Json(LinkResponse {
                token_id: issued.token_id,
                token: issued.token.expose().to_owned(),
            })
            .into_response()
        }
        Err(LinkError::Invalid) => error_response(StatusCode::BAD_REQUEST, "invalid", None),
        Err(LinkError::Unauthorized) => {
            tracing::warn!(reason = "password", "request rejected");
            error_response(StatusCode::UNAUTHORIZED, "unauthorized", None)
        }
        Err(LinkError::Locked { retry_after }) => {
            tracing::warn!(reason = "locked", "request rejected");
            let secs = retry_after.as_secs().max(1);
            error_response(StatusCode::TOO_MANY_REQUESTS, "locked", Some(secs))
        }
        Err(LinkError::Internal) => {
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal", None)
        }
    }
}
