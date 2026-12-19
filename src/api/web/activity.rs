use axum::Json;
use axum::extract::Query;
use axum::extract::State;
use axum::extract::rejection::QueryRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};

use super::session::{WebState, unauthorized};
use super::{failure, invalid};
use crate::schemas::ActivityParams;

pub async fn activity(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<ActivityParams>, QueryRejection>,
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
    match state.library.activity(filter).await {
        Ok(page) => Json(page).into_response(),
        Err(e) => failure(e),
    }
}

pub async fn facets(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    match state.library.activity_facets().await {
        Ok(facets) => Json(facets).into_response(),
        Err(e) => failure(e),
    }
}
