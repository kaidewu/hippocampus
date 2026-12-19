use std::sync::Arc;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, State};
use axum::routing::post;
use axum::{Json, Router};

use crate::schemas::{CAPTURE_V, CaptureAccepted};
use crate::services::CaptureService;

const CAPTURE_BODY_LIMIT: usize = 1024;
const SETTLE: Duration = Duration::from_secs(2);

pub fn routes(capture: Arc<CaptureService>) -> Router {
    Router::new()
        .route("/v1/capture", post(accept))
        .layer(DefaultBodyLimit::max(CAPTURE_BODY_LIMIT))
        .with_state(capture)
}

async fn accept(State(capture): State<Arc<CaptureService>>) -> Json<CaptureAccepted> {
    let queued = capture.queued();
    tokio::spawn(async move {
        tokio::time::sleep(SETTLE).await;
        capture.drain().await;
    });
    Json(CaptureAccepted {
        v: CAPTURE_V,
        queued,
    })
}
