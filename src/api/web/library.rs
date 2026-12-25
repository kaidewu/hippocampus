use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use uuid::Uuid;

use super::detail::detail_failure;
use super::session::{WebState, unauthorized};
use super::{failure, invalid};
use crate::api::link::error_response;
use crate::schemas::{ConversationListParams, DocListParams, NodeListParams};

pub async fn nodes(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<NodeListParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok((filter, sort, at)) = params.check() else {
        return invalid();
    };
    match state.library.nodes(filter, sort, at).await {
        Ok(page) => Json(page).into_response(),
        Err(e) => failure(e),
    }
}

pub async fn documents(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<DocListParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok((filter, sort, at)) = params.check() else {
        return invalid();
    };
    match state.library.documents(filter, sort, at).await {
        Ok(page) => Json(page).into_response(),
        Err(e) => failure(e),
    }
}

pub async fn conversations(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<ConversationListParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok(at) = params.check() else {
        return invalid();
    };
    match state.library.conversations(at).await {
        Ok(page) => Json(page).into_response(),
        Err(e) => failure(e),
    }
}

pub async fn conversation(
    State(state): State<WebState>,
    headers: HeaderMap,
    id: Result<Path<String>, PathRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Path(id)) = id else {
        return invalid();
    };
    let Ok(id) = Uuid::try_parse(&id) else {
        return invalid();
    };
    match state.library.conversation(id).await {
        Ok(Some(detail)) => Json(detail).into_response(),
        Ok(None) => error_response(StatusCode::NOT_FOUND, "not_found", None),
        Err(e) => detail_failure(e),
    }
}
