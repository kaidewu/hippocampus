use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, JsonRejection};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};

use super::link::error_response;
use crate::domain::{is_sha256_hex, marker_id};
use crate::schemas::{
    BlobsMissingRequest, BlobsMissingResponse, MAX_BLOB_BYTES, MAX_MISSING_QUERY, MarkerResponse,
    WIRE_V,
};
use crate::storage::Storage;
use crate::storage::blob::{BlobError, BlobStore};

const MISSING_BODY_LIMIT: usize = 256 * 1024;
const MARKER_NAME_MAX: usize = 64;

#[derive(Clone)]
struct BlobsState {
    storage: Arc<dyn Storage>,
    blobs: BlobStore,
}

pub fn routes(storage: Arc<dyn Storage>, blobs: BlobStore) -> Router {
    let transfer = get(get_blob).merge(put(put_blob).layer(DefaultBodyLimit::max(MAX_BLOB_BYTES)));
    Router::new()
        .route("/v1/blobs/{sha256}", transfer)
        .route(
            "/v1/blobs/missing",
            post(missing).layer(DefaultBodyLimit::max(MISSING_BODY_LIMIT)),
        )
        .route("/v1/markers/{name}", get(marker))
        .with_state(BlobsState { storage, blobs })
}

fn invalid() -> Response {
    error_response(StatusCode::BAD_REQUEST, "invalid", None)
}

fn unavailable() -> Response {
    error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None)
}

fn blob_failure(error: &BlobError) -> Response {
    match error {
        BlobError::BadHash => invalid(),
        BlobError::HashMismatch => {
            error_response(StatusCode::UNPROCESSABLE_ENTITY, "invalid", None)
        }
        BlobError::Io(_) => unavailable(),
    }
}

async fn get_blob(State(state): State<BlobsState>, Path(sha256): Path<String>) -> Response {
    let path = match state.blobs.path(&sha256) {
        Ok(path) => path,
        Err(error) => return blob_failure(&error),
    };
    match tokio::task::spawn_blocking(move || std::fs::read(path)).await {
        Ok(Ok(bytes)) => {
            ([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response()
        }
        Ok(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            error_response(StatusCode::NOT_FOUND, "not_found", None)
        }
        _ => unavailable(),
    }
}

async fn put_blob(
    State(state): State<BlobsState>,
    Path(sha256): Path<String>,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if !is_sha256_hex(&sha256) {
        return invalid();
    }
    let body = match body {
        Ok(body) => body,
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return error_response(StatusCode::PAYLOAD_TOO_LARGE, "too_large", None);
        }
        Err(_) => return invalid(),
    };
    let size = match state.storage.blob_size(&sha256).await {
        Ok(Some(size)) => size,
        Ok(None) => return error_response(StatusCode::CONFLICT, "missing_dependency", None),
        Err(_) => return unavailable(),
    };
    if i64::try_from(body.len()).ok() != Some(size) {
        return error_response(StatusCode::UNPROCESSABLE_ENTITY, "invalid", None);
    }
    let blobs = state.blobs.clone();
    let bytes = body.len();
    match tokio::task::spawn_blocking(move || blobs.put(&sha256, &body)).await {
        Ok(Ok(_)) => {
            tracing::info!(bytes, "blob put");
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(Err(error)) => blob_failure(&error),
        Err(_) => unavailable(),
    }
}

async fn missing(
    State(state): State<BlobsState>,
    request: Result<Json<BlobsMissingRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(json) => json,
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return error_response(StatusCode::PAYLOAD_TOO_LARGE, "too_large", None);
        }
        Err(_) => return invalid(),
    };
    if request.v != WIRE_V {
        return error_response(StatusCode::UNPROCESSABLE_ENTITY, "unsupported", None);
    }
    if request.sha256.len() > MAX_MISSING_QUERY || !request.sha256.iter().all(|s| is_sha256_hex(s))
    {
        return invalid();
    }
    let blobs = state.blobs.clone();
    let asked = request.sha256.len();
    let found = tokio::task::spawn_blocking(move || {
        let mut absent = Vec::new();
        for sha in request.sha256 {
            if !blobs.has(&sha)? {
                absent.push(sha);
            }
        }
        Ok::<_, BlobError>(absent)
    })
    .await;
    match found {
        Ok(Ok(missing)) => {
            tracing::info!(asked, missing = missing.len(), "blobs missing");
            Json(BlobsMissingResponse { v: WIRE_V, missing }).into_response()
        }
        Ok(Err(error)) => blob_failure(&error),
        Err(_) => unavailable(),
    }
}

fn valid_marker_name(name: &str) -> bool {
    (1..=MARKER_NAME_MAX).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b':' || b == b'-')
}

async fn marker(State(state): State<BlobsState>, Path(name): Path<String>) -> Response {
    if !valid_marker_name(&name) {
        return invalid();
    }
    match state.storage.has_change(marker_id(&name)).await {
        Ok(present) => Json(MarkerResponse { v: WIRE_V, present }).into_response(),
        Err(_) => unavailable(),
    }
}
