use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::domain::AuthorityCert;

/// Public: a certificate, never a file and never a key.
pub async fn authority(State(cert): State<Option<AuthorityCert>>) -> Response {
    match cert {
        Some(cert) => (
            [(header::CONTENT_TYPE, "application/pkix-cert")],
            cert.der().to_vec(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
