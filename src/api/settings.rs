use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};

use super::link::error_response;
use super::merge::bad_body;
use crate::cli::config::ConfigError;
use crate::schemas::ConfigSet;
use crate::services::{SettingsError, SettingsService};

const CONFIG_BODY_LIMIT: usize = 4096;

pub fn routes(settings: Arc<SettingsService>) -> Router {
    Router::new()
        .route("/v1/config", get(view).put(set))
        .layer(DefaultBodyLimit::max(CONFIG_BODY_LIMIT))
        .with_state(settings)
}

fn failure(error: SettingsError) -> Response {
    let (status, code) = match error {
        SettingsError::Unsupported => (StatusCode::UNPROCESSABLE_ENTITY, "unsupported"),
        SettingsError::Config(ConfigError::Timezone(_)) => {
            (StatusCode::UNPROCESSABLE_ENTITY, "unknown_timezone")
        }
        SettingsError::Config(ConfigError::AuthValue) => {
            (StatusCode::UNPROCESSABLE_ENTITY, "invalid_value")
        }
        SettingsError::Config(ConfigError::NeedsToken(_)) => {
            (StatusCode::UNPROCESSABLE_ENTITY, "needs_token")
        }
        SettingsError::Config(e) => {
            tracing::warn!(error = %e, "config request failed");
            (StatusCode::SERVICE_UNAVAILABLE, "unavailable")
        }
    };
    error_response(status, code, None)
}

async fn view(State(settings): State<Arc<SettingsService>>) -> Response {
    match settings.view() {
        Ok(view) => Json(view).into_response(),
        Err(e) => failure(e),
    }
}

async fn set(
    State(settings): State<Arc<SettingsService>>,
    request: Result<Json<ConfigSet>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(json) => json,
        Err(rejection) => return bad_body(&rejection),
    };
    match settings.set(request) {
        Ok(response) => Json(response).into_response(),
        Err(e) => failure(e),
    }
}
