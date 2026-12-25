use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};

use super::failure;
use super::session::{WebState, unauthorized};

pub async fn persona(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if state.remaining_secs(&headers).is_none() {
        return unauthorized();
    }
    match state.library.persona().await {
        Ok(body) => Json(body).into_response(),
        Err(e) => failure(e),
    }
}
