use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};

use super::session::{WebState, unauthorized};
use super::{failure, invalid};
use crate::schemas::SuggestParams;

pub async fn suggest(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<SuggestParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok(folded) = params.check() else {
        return invalid();
    };
    match state.library.suggest(&folded).await {
        Ok(response) => Json(response).into_response(),
        Err(e) => failure(e),
    }
}
