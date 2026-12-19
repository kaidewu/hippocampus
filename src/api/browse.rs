use std::sync::Arc;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};

use super::link::error_response;
use super::merge::{failure, status_of};
use crate::schemas::{DocListParams, NodeListParams, ReadInput, SearchParams};
use crate::services::{LibraryService, MemoryService, RecallService};

#[derive(Clone)]
struct BrowseState {
    memory: Arc<MemoryService>,
    recall: Arc<RecallService>,
    library: Arc<LibraryService>,
}

pub fn routes(
    memory: Arc<MemoryService>,
    recall: Arc<RecallService>,
    library: Arc<LibraryService>,
) -> Router {
    Router::new()
        .route("/v1/search", get(search))
        .route("/v1/library/nodes", get(nodes))
        .route("/v1/library/documents", get(documents))
        .route("/v1/read", get(read))
        .with_state(BrowseState {
            memory,
            recall,
            library,
        })
}

fn invalid() -> Response {
    error_response(StatusCode::BAD_REQUEST, "invalid", None)
}

async fn search(
    State(state): State<BrowseState>,
    query: Result<Query<SearchParams>, QueryRejection>,
) -> Response {
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok(filter) = params.check() else {
        return invalid();
    };
    match state.recall.search(params.query(), &filter).await {
        Ok(response) => Json(response).into_response(),
        Err(e) => failure(e, status_of),
    }
}

async fn nodes(
    State(state): State<BrowseState>,
    query: Result<Query<NodeListParams>, QueryRejection>,
) -> Response {
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok((filter, sort, at)) = params.check() else {
        return invalid();
    };
    match state.library.nodes(filter, sort, at).await {
        Ok(page) => Json(page).into_response(),
        Err(e) => failure(e, status_of),
    }
}

async fn documents(
    State(state): State<BrowseState>,
    query: Result<Query<DocListParams>, QueryRejection>,
) -> Response {
    let Ok(Query(params)) = query else {
        return invalid();
    };
    let Ok((filter, sort, at)) = params.check() else {
        return invalid();
    };
    match state.library.documents(filter, sort, at).await {
        Ok(page) => Json(page).into_response(),
        Err(e) => failure(e, status_of),
    }
}

async fn read(
    State(state): State<BrowseState>,
    query: Result<Query<ReadInput>, QueryRejection>,
) -> Response {
    let Ok(Query(input)) = query else {
        return invalid();
    };
    match state.memory.read(input).await {
        Ok(output) => Json(output).into_response(),
        Err(e) => failure(e, status_of),
    }
}
