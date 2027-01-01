pub mod auth;
pub mod authority;
pub mod blobs;
pub mod browse;
pub mod capture;
pub mod changes;
pub mod cloud_auth;
pub mod cloud_guard;
pub mod doctor;
pub mod forget;
pub mod guard;
pub mod link;
pub mod merge;
pub mod persona;
pub mod profile;
pub mod scheme;
pub mod settings;
pub mod sync_local;
pub mod tls;
pub mod web;

use std::sync::Arc;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::middleware::{from_fn, from_fn_with_state};
use axum::routing::{get, post};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::api::auth::Access;
pub use crate::api::scheme::Scheme;
pub use crate::api::sync_local::LocalSync;
use crate::api::web::WebAssets;
use crate::domain::AuthorityCert;
use crate::mcp::HippocampusMcp;
use crate::services::{
    AuthService, CaptureService, LibraryService, MemoryService, RecallService, SessionService,
    SettingsService,
};
use crate::storage::Storage;
use crate::storage::blob::BlobStore;

const LINK_BODY_LIMIT: usize = 4096;

type McpService = StreamableHttpService<HippocampusMcp, LocalSessionManager>;

fn mcp_service(
    memory: Arc<MemoryService>,
    recall: Arc<RecallService>,
    shutdown: &CancellationToken,
) -> McpService {
    let config = StreamableHttpServerConfig::default()
        .disable_allowed_hosts()
        .with_cancellation_token(shutdown.child_token());
    StreamableHttpService::new(
        move || Ok(HippocampusMcp::new(memory.clone(), recall.clone())),
        Arc::new(LocalSessionManager::default()),
        config,
    )
}

pub fn router(
    memory: Arc<MemoryService>,
    recall: Arc<RecallService>,
    capture: Arc<CaptureService>,
    access: Access,
    sync: LocalSync,
    settings: Arc<SettingsService>,
    shutdown: &CancellationToken,
) -> Router {
    let access = Arc::new(access);
    let library = Arc::new(LibraryService::new(sync.storage.clone()));
    Router::new()
        .route_service(
            "/mcp",
            mcp_service(memory.clone(), recall.clone(), shutdown),
        )
        .merge(sync_local::routes(sync))
        .merge(capture::routes(capture))
        .merge(forget::routes(memory.clone()))
        .merge(merge::routes(memory.clone()))
        .merge(profile::routes(memory.clone()))
        .merge(persona::routes(memory.clone()))
        .merge(browse::routes(memory.clone(), recall, library))
        .merge(settings::routes(settings))
        .merge(doctor::routes(memory))
        .layer(from_fn_with_state(access.clone(), auth::bearer))
        .layer(from_fn_with_state(access, guard::host_origin))
}

pub fn cloud_router(
    memory: Arc<MemoryService>,
    recall: Arc<RecallService>,
    auth: Arc<AuthService>,
    storage: Arc<dyn Storage>,
    blobs: BlobStore,
    assets: WebAssets,
    shutdown: &CancellationToken,
) -> Router {
    CloudApi {
        memory,
        recall,
        auth,
        storage,
        blobs,
        assets,
        scheme: Scheme::Http,
        authority: None,
    }
    .router(shutdown)
}

pub struct CloudApi {
    pub memory: Arc<MemoryService>,
    pub recall: Arc<RecallService>,
    pub auth: Arc<AuthService>,
    pub storage: Arc<dyn Storage>,
    pub blobs: BlobStore,
    pub assets: WebAssets,
    pub scheme: Scheme,
    pub authority: Option<AuthorityCert>,
}

impl CloudApi {
    pub fn router(self, shutdown: &CancellationToken) -> Router {
        let Self {
            memory,
            recall,
            auth,
            storage,
            blobs,
            assets,
            scheme,
            authority,
        } = self;
        let library = Arc::new(LibraryService::new(storage.clone()));
        let bearer = Router::new()
            .route_service(
                "/mcp",
                mcp_service(memory.clone(), recall.clone(), shutdown),
            )
            .merge(changes::routes(memory, storage.clone(), auth.store()))
            .merge(blobs::routes(storage, blobs))
            .layer(from_fn_with_state(auth.store(), cloud_auth::device_bearer));
        let link = Router::new()
            .route("/v1/link", post(link::link))
            .route("/v1/relink", post(link::relink))
            .layer(DefaultBodyLimit::max(LINK_BODY_LIMIT))
            .with_state(auth.clone());
        // Registered without an authority too, or the web fallback would answer.
        let public = Router::new()
            .route("/v1/authority", get(authority::authority))
            .with_state(authority);
        let device = bearer
            .merge(link)
            .merge(public)
            .layer(from_fn(cloud_guard::no_browser));
        device.merge(web::routes_over(
            scheme,
            auth,
            Arc::new(SessionService::new()),
            recall,
            library,
            assets,
        ))
    }
}

pub async fn serve(
    listener: TcpListener,
    router: Router,
    shutdown: CancellationToken,
) -> std::io::Result<()> {
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await
}
