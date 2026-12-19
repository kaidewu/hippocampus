use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;

use super::link::error_response;

pub async fn no_browser(req: Request, next: Next) -> Response {
    if req.headers().contains_key(header::ORIGIN) {
        tracing::warn!(reason = "origin", "request rejected");
        return error_response(StatusCode::FORBIDDEN, "forbidden", None);
    }
    next.run(req).await
}
