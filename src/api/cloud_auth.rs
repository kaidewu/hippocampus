use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;

use super::link::error_response;
use crate::domain::{DeviceToken, well_formed_device};
use crate::storage::CloudAuthStore;
use uuid::Uuid;

#[derive(Clone, Copy, Debug)]
pub struct TokenId(pub Uuid);

fn unauthorized() -> Response {
    error_response(StatusCode::UNAUTHORIZED, "unauthorized", None)
}

pub async fn device_bearer(
    State(store): State<Arc<dyn CloudAuthStore>>,
    mut req: Request,
    next: Next,
) -> Response {
    let presented = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| well_formed_device(t));
    let Some(presented) = presented else {
        tracing::warn!(reason = "token", "request rejected");
        return unauthorized();
    };
    match store.active_token(&DeviceToken::digest_of(presented)).await {
        Ok(Some(token_id)) => {
            req.extensions_mut().insert(TokenId(token_id));
            next.run(req).await
        }
        Ok(None) => {
            tracing::warn!(reason = "token", "request rejected");
            unauthorized()
        }
        Err(_) => {
            tracing::error!(reason = "storage", "token check failed");
            error_response(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None)
        }
    }
}
