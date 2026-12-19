use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use uuid::Uuid;

use super::session::{WebState, session_cookie, unauthorized};
use super::{failure, invalid};
use crate::api::link::error_response;
use crate::schemas::{DeviceStatus, PasswordChange, SettingsResponse};
use crate::services::{AuthError, PasswordChangeError};

fn internal() -> Response {
    error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal", None)
}

pub async fn settings(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let rows = match state.auth.list().await {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(error = %e, "web request failed");
            return internal();
        }
    };
    let head = match state.library.changes_head().await {
        Ok(head) => head,
        Err(e) => return failure(e),
    };
    Json(SettingsResponse {
        password_managed: state.auth.password_managed(),
        head,
        devices: rows
            .into_iter()
            .map(|t| DeviceStatus {
                token_id: t.token_id,
                name: t.name,
                created_at: t.created_at,
                revoked_at: t.revoked_at,
                last_seen_at: t.last_seen_at,
                pull_cursor: t.pull_cursor,
                device_id: t.device_id,
            })
            .collect(),
    })
    .into_response()
}

pub async fn revoke_device(
    State(state): State<WebState>,
    headers: HeaderMap,
    token_id: Result<Path<String>, PathRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Path(raw)) = token_id else {
        return invalid();
    };
    let Ok(token_id) = Uuid::parse_str(&raw) else {
        return invalid();
    };
    match state.auth.revoke(token_id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(AuthError::NotFound) => error_response(StatusCode::NOT_FOUND, "not_found", None),
        Err(AuthError::AlreadyRevoked) => {
            error_response(StatusCode::CONFLICT, "already_revoked", None)
        }
        Err(e) => {
            tracing::warn!(error = %e, "web request failed");
            internal()
        }
    }
}

pub async fn change_password(
    State(state): State<WebState>,
    headers: HeaderMap,
    body: Result<Json<PasswordChange>, JsonRejection>,
) -> Response {
    let Some(cookie) = state
        .remaining_secs(&headers)
        .and_then(|_| session_cookie(&headers))
    else {
        return unauthorized();
    };
    let Json(body) = match body {
        Ok(json) => json,
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return error_response(StatusCode::PAYLOAD_TOO_LARGE, "invalid", None);
        }
        Err(_) => return invalid(),
    };
    match state.auth.change_password(&body.current, &body.new).await {
        Ok(()) => {
            let sessions_revoked = state.sessions.revoke_others(cookie);
            tracing::info!(sessions_revoked, "admin password changed");
            StatusCode::NO_CONTENT.into_response()
        }
        Err(PasswordChangeError::Managed) => error_response(StatusCode::CONFLICT, "managed", None),
        Err(PasswordChangeError::Invalid) => {
            error_response(StatusCode::BAD_REQUEST, "invalid_password", None)
        }
        Err(PasswordChangeError::BadRequest) => invalid(),
        Err(PasswordChangeError::WrongPassword) => {
            tracing::warn!(reason = "password", "request rejected");
            error_response(StatusCode::FORBIDDEN, "wrong_password", None)
        }
        Err(PasswordChangeError::Locked { retry_after }) => {
            tracing::warn!(reason = "locked", "request rejected");
            let secs = retry_after.as_secs().max(1);
            error_response(StatusCode::TOO_MANY_REQUESTS, "locked", Some(secs))
        }
        Err(PasswordChangeError::Internal) => internal(),
    }
}
