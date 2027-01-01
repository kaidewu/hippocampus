mod activity;
mod assets;
mod detail;
mod dictionary;
mod graph;
mod library;
mod persona;
mod relation;
mod search;
mod session;
mod settings;
mod suggest;
mod timeline;

use std::sync::Arc;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{from_fn_with_state, map_response};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, delete, get, post};

pub use assets::WebAssets;
use assets::{encode_next, path_is_safe};
use session::{WebState, same_origin, unauthorized};

use crate::api::Scheme;
use crate::api::link::error_response;
use crate::services::{AuthService, LibraryService, RecallService, ServiceError, SessionService};

const LOGIN_BODY_LIMIT: usize = 4096;
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

#[derive(Clone)]
struct Pages {
    state: WebState,
    assets: WebAssets,
}

pub fn routes(
    auth: Arc<AuthService>,
    sessions: Arc<SessionService>,
    recall: Arc<RecallService>,
    library: Arc<LibraryService>,
    assets: WebAssets,
) -> Router {
    routes_over(Scheme::Http, auth, sessions, recall, library, assets)
}

pub fn routes_over(
    scheme: Scheme,
    auth: Arc<AuthService>,
    sessions: Arc<SessionService>,
    recall: Arc<RecallService>,
    library: Arc<LibraryService>,
    assets: WebAssets,
) -> Router {
    let state = WebState {
        scheme,
        auth,
        sessions,
        recall,
        library,
    };
    let api = Router::new()
        .route(
            "/api/session",
            get(session::current)
                .post(session::login)
                .delete(session::logout),
        )
        .route("/api/search", get(search::search))
        .route("/api/search/facets", get(search::facets))
        .route("/api/suggest", get(suggest::suggest))
        .route("/api/graph", get(graph::graph))
        .route("/api/persona", get(persona::persona))
        .route("/api/dictionary", get(dictionary::dictionary))
        .route("/api/activity", get(activity::activity))
        .route("/api/activity/facets", get(activity::facets))
        .route("/api/settings", get(settings::settings))
        .route(
            "/api/settings/devices/{token_id}",
            delete(settings::revoke_device),
        )
        .route("/api/settings/password", post(settings::change_password))
        .route("/api/library/nodes", get(library::nodes))
        .route("/api/library/documents", get(library::documents))
        .route("/api/conversations", get(library::conversations))
        .route("/api/conversations/{id}", get(library::conversation))
        .route("/api/nodes/{key}", get(detail::node))
        .route("/api/nodes/{key}/documents", get(detail::node_documents))
        .route("/api/nodes/{key}/history", get(detail::node_history))
        .route("/api/docs/{key}", get(detail::document))
        .route("/api/relation", get(relation::relation))
        .route("/api/timeline/periods", get(timeline::periods))
        .route("/api/timeline/memories", get(timeline::memories))
        .route("/api/timeline/choices", get(timeline::choices))
        .route("/api", any(api_fallback))
        .route("/api/{*rest}", any(api_fallback))
        .layer(DefaultBodyLimit::max(LOGIN_BODY_LIMIT))
        .layer(from_fn_with_state(scheme, same_origin))
        .layer(map_response(no_store))
        .with_state(state.clone());
    let pages = Router::new()
        .fallback(page)
        .with_state(Pages { state, assets });
    api.merge(pages)
}

fn invalid() -> Response {
    error_response(StatusCode::BAD_REQUEST, "invalid", None)
}

fn failure(error: ServiceError) -> Response {
    match error {
        ServiceError::Invalid(_) => invalid(),
        ServiceError::Storage(e) => {
            tracing::warn!(kind = e.kind(), "web request failed");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal", None)
        }
    }
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn api_fallback(State(state): State<WebState>, req: Request) -> Response {
    if state.remaining_secs(req.headers()).is_none() {
        return unauthorized();
    }
    error_response(StatusCode::NOT_FOUND, "not_found", None)
}

fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

fn html(body: Vec<u8>) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

fn static_file(mime: &str, body: Vec<u8>, immutable: bool) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    if let Ok(value) = HeaderValue::from_str(mime) {
        response.headers_mut().insert(header::CONTENT_TYPE, value);
    }
    if immutable {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(IMMUTABLE));
    }
    response
}

async fn page(State(pages): State<Pages>, req: Request) -> Response {
    let path = req.uri().path();
    if !matches!(*req.method(), Method::GET | Method::HEAD)
        || ["/v1", "/mcp"].iter().any(|p| {
            path.strip_prefix(p)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
        || !path_is_safe(path)
    {
        return not_found();
    }
    let name = path.trim_start_matches('/');
    if name != "index.html"
        && !name.is_empty()
        && let Some(file) = pages.assets.file(name)
    {
        return static_file(
            file.metadata.mimetype(),
            file.data.into_owned(),
            name.starts_with("assets/"),
        );
    }
    if name.starts_with("assets/") {
        return not_found();
    }
    let Some(index) = pages.assets.index() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "text/plain")],
            "web UI not built: run `pnpm -C web build` and rebuild hippocampus",
        )
            .into_response();
    };
    if path != "/login" && pages.state.remaining_secs(req.headers()).is_none() {
        tracing::warn!(reason = "session", "request rejected");
        let target = req.uri().path_and_query().map_or(path, |pq| pq.as_str());
        return Redirect::to(&format!("/login?next={}", encode_next(target))).into_response();
    }
    html(index.data.into_owned())
}
