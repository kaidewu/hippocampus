use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, Extension, RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};

use super::cloud_auth::TokenId;
use super::link::error_response;
use crate::schemas::{PullParams, PullResponse, PushRequest, PushResponse, WIRE_V};
use crate::services::MemoryService;
use crate::storage::{CloudAuthStore, Contact, Storage};
use crate::sync::{ApplyError, wire};

const BODY_LIMIT: usize = 16 * 1024 * 1024;
const MAX_BATCH: usize = 500;
const PAGE_BYTES: usize = 4 * 1024 * 1024;
const CLOUD_DEVICE: &str = "cloud";

#[derive(Clone)]
struct ChangesState {
    memory: Arc<MemoryService>,
    storage: Arc<dyn Storage>,
    auth: Arc<dyn CloudAuthStore>,
}

pub fn routes(
    memory: Arc<MemoryService>,
    storage: Arc<dyn Storage>,
    auth: Arc<dyn CloudAuthStore>,
) -> Router {
    Router::new()
        .route("/v1/changes", post(push).get(pull))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(ChangesState {
            memory,
            storage,
            auth,
        })
}

impl ChangesState {
    async fn record(&self, token: TokenId, pull_cursor: Option<i64>, device_id: Option<String>) {
        let contact = Contact {
            at: now_ms(),
            pull_cursor,
            device_id,
        };
        if self.auth.record_contact(token.0, &contact).await.is_err() {
            tracing::warn!(reason = "storage", "contact not recorded");
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn unprocessable(error: &ApplyError) -> Response {
    let kind = match error {
        ApplyError::Unsupported { .. } => "unsupported",
        _ => "invalid",
    };
    error_response(StatusCode::UNPROCESSABLE_ENTITY, kind, None)
}

fn apply_failure(error: &ApplyError) -> Response {
    match error {
        ApplyError::MissingDependency { .. } => {
            error_response(StatusCode::CONFLICT, "missing_dependency", None)
        }
        ApplyError::Storage(_) => {
            error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None)
        }
        other => unprocessable(other),
    }
}

async fn push(
    State(state): State<ChangesState>,
    Extension(token): Extension<TokenId>,
    request: Result<Json<PushRequest>, JsonRejection>,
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
    if request.v != WIRE_V {
        return error_response(StatusCode::UNPROCESSABLE_ENTITY, "unsupported", None);
    }
    if request.changes.len() > MAX_BATCH {
        return error_response(StatusCode::PAYLOAD_TOO_LARGE, "too_large", None);
    }
    let mut records = Vec::with_capacity(request.changes.len());
    for change in request.changes {
        match wire::decode(change) {
            Ok(record) => records.push(record),
            Err(error) => return unprocessable(&error),
        }
    }
    let Some(first) = records.first() else {
        state.record(token, None, None).await;
        return Json(PushResponse {
            v: WIRE_V,
            applied: 0,
            duplicates: 0,
        })
        .into_response();
    };
    let device = first.device_id.as_str();
    if device == CLOUD_DEVICE || records.iter().any(|r| r.device_id != device) {
        return error_response(StatusCode::UNPROCESSABLE_ENTITY, "invalid", None);
    }
    state.record(token, None, Some(device.to_owned())).await;
    match state.memory.apply(&records).await {
        Ok(report) => {
            tracing::info!(
                changes = records.len(),
                applied = report.applied,
                duplicates = report.duplicates,
                "sync push"
            );
            Json(PushResponse {
                v: WIRE_V,
                applied: report.applied,
                duplicates: report.duplicates,
            })
            .into_response()
        }
        Err(error) => apply_failure(&error),
    }
}

async fn pull(
    State(state): State<ChangesState>,
    Extension(token): Extension<TokenId>,
    RawQuery(raw): RawQuery,
) -> Response {
    let Some(PullParams { after }) = PullParams::parse(raw.as_deref()) else {
        return error_response(StatusCode::BAD_REQUEST, "invalid", None);
    };
    state.record(token, Some(after), None).await;
    let Ok(rows) = state
        .storage
        .changes_after(after, MAX_BATCH as u32 + 1)
        .await
    else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None);
    };
    let Ok(head) = state.storage.changes_head().await else {
        return error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None);
    };
    let available = rows.len();
    let mut changes = Vec::new();
    let mut next_cursor = after;
    let mut bytes = 0usize;
    for row in rows.iter().take(MAX_BATCH) {
        let Ok(change) = wire::encode(&row.record) else {
            return error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal", None);
        };
        if !changes.is_empty() && bytes + change.payload.len() > PAGE_BYTES {
            break;
        }
        bytes += change.payload.len();
        next_cursor = row.seq;
        changes.push(change);
    }
    let has_more = changes.len() < available;
    tracing::info!(after, rows = changes.len(), has_more, "sync pull");
    Json(PullResponse {
        v: WIRE_V,
        changes,
        next_cursor,
        has_more,
        head,
    })
    .into_response()
}
