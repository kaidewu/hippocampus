use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

use super::invalid;
use super::session::{WebState, unauthorized};
use crate::api::link::error_response;
use crate::domain::ErrorCode;
use crate::schemas::{DocListParams, HistoryParams};
use crate::services::ServiceError;

pub(super) fn detail_failure(error: ServiceError) -> Response {
    match error {
        ServiceError::Invalid(issues) => match issues.first().map(|i| i.code) {
            Some(ErrorCode::UnknownHandle) => {
                error_response(StatusCode::NOT_FOUND, "not_found", None)
            }
            Some(ErrorCode::AmbiguousHandle) => {
                error_response(StatusCode::CONFLICT, "ambiguous", None)
            }
            Some(ErrorCode::Forgotten) => error_response(StatusCode::GONE, "forgotten", None),
            _ => invalid(),
        },
        ServiceError::Storage(e) => {
            tracing::warn!(kind = e.kind(), "web request failed");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal", None)
        }
    }
}

pub async fn node(
    State(state): State<WebState>,
    headers: HeaderMap,
    key: Result<Path<String>, PathRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Path(key)) = key else {
        return invalid();
    };
    match state.library.node(&format!("n:{key}")).await {
        Ok(detail) => Json(detail).into_response(),
        Err(e) => detail_failure(e),
    }
}

pub async fn node_documents(
    State(state): State<WebState>,
    headers: HeaderMap,
    key: Result<Path<String>, PathRejection>,
    query: Result<Query<DocListParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let (Ok(Path(key)), Ok(Query(params))) = (key, query) else {
        return invalid();
    };
    let Ok((filter, sort, at)) = params.check() else {
        return invalid();
    };
    match state
        .library
        .node_documents(&format!("n:{key}"), filter, sort, at)
        .await
    {
        Ok(page) => Json(page).into_response(),
        Err(e) => detail_failure(e),
    }
}

pub async fn node_history(
    State(state): State<WebState>,
    headers: HeaderMap,
    key: Result<Path<String>, PathRejection>,
    query: Result<Query<HistoryParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let (Ok(Path(key)), Ok(Query(params))) = (key, query) else {
        return invalid();
    };
    let Ok(before) = params.check() else {
        return invalid();
    };
    match state
        .library
        .node_history(&format!("n:{key}"), before)
        .await
    {
        Ok(page) => Json(page).into_response(),
        Err(e) => detail_failure(e),
    }
}

pub async fn document(
    State(state): State<WebState>,
    headers: HeaderMap,
    key: Result<Path<String>, PathRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Path(key)) = key else {
        return invalid();
    };
    match state.library.document(&format!("d:{key}")).await {
        Ok(detail) => Json(detail).into_response(),
        Err(e) => detail_failure(e),
    }
}
