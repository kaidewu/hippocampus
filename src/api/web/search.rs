use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};

use super::session::{WebState, unauthorized};
use super::{failure, invalid};
use crate::schemas::SearchParams;

pub async fn search(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<SearchParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok(filter) = params.check() else {
        return invalid();
    };
    match state.recall.search(params.query(), &filter).await {
        Ok(response) => Json(response).into_response(),
        Err(e) => failure(e),
    }
}

pub async fn facets(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    match state.recall.search_facets().await {
        Ok(facets) => Json(facets).into_response(),
        Err(e) => failure(e),
    }
}
