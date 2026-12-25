use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};

use super::detail::detail_failure;
use super::invalid;
use super::session::{WebState, unauthorized};
use crate::schemas::timeline::{ChoicesParams, MemoriesParams, PeriodsParams};

pub async fn periods(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<PeriodsParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok((year, scope)) = params.check() else {
        return invalid();
    };
    match state.library.timeline_periods(year, &scope).await {
        Ok(periods) => Json(periods).into_response(),
        Err(e) => detail_failure(e),
    }
}

pub async fn memories(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<MemoriesParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok((period, scope, at)) = params.check() else {
        return invalid();
    };
    match state.library.timeline_memories(period, &scope, at).await {
        Ok(page) => Json(page).into_response(),
        Err(e) => detail_failure(e),
    }
}

pub async fn choices(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<ChoicesParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Query(params)) = query else {
        return invalid();
    };
    match state.library.timeline_choices(params.check()).await {
        Ok(choices) => Json(choices).into_response(),
        Err(e) => detail_failure(e),
    }
}
