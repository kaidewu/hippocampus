use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};

use super::detail::detail_failure;
use super::invalid;
use super::session::{WebState, unauthorized};
use crate::schemas::RelationParams;

pub async fn relation(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<RelationParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let found = state
        .library
        .relation(&params.from, &params.edge_type, &params.to)
        .await;
    match found {
        Ok(detail) => Json(detail).into_response(),
        Err(e) => detail_failure(e),
    }
}
