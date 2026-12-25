use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};

use super::session::{WebState, unauthorized};
use super::{failure, invalid};
use crate::schemas::DictionaryParams;

pub async fn dictionary(
    State(state): State<WebState>,
    headers: HeaderMap,
    query: Result<Query<DictionaryParams>, QueryRejection>,
) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok((folded, at)) = params.check() else {
        return invalid();
    };
    match state.library.dictionary(folded.as_deref(), at).await {
        Ok(page) => Json(page).into_response(),
        Err(e) => failure(e),
    }
}
