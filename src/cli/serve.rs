use std::fmt;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::Args;
use sqlx::postgres::PgConnectOptions;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::CliError;
use super::cloud_banner::write_banner;
use super::cloud_tls::{CHECK_EVERY, ServedTls, TlsMode};
use super::config::ConfigFile;
use super::logging::init_logging;
use super::own_cert::OwnCertArgs;
use crate::api;
use crate::api::auth::{Access, TokenDigest};
use crate::api::tls::{TlsLimits, TlsListener, serve_tls};
use crate::api::web::WebAssets;
use crate::api::{CloudApi, LocalSync, Scheme};
use crate::domain::AdminPassword;
use crate::recall::chunk::index_version;
use crate::recall::{EmbeddingEngine, ModelError, ModelManager};
use crate::schemas::config::{CloudLink, Config};
use crate::services::{
    AuthService, CaptureService, Indexer, MemoryService, RecallService, SemanticService,
    SettingsService, SyncService, spool_dir,
};
use crate::storage::blob::BlobStore;
use crate::storage::postgres::PgStorage;
use crate::storage::sqlite::{Role, SqliteStorage};
use crate::storage::{CloudAuthStore, Storage};
use crate::sync::client::SyncClient;
use crate::sync::schedule::SyncTiming;

const CLOUD_DB_FILE: &str = "hippocampus.db";
const CLOUD_MODEL_DIR: &str = "model";
const CLOUD_BLOB_DIR: &str = "blobs";
const MAX_PASSWORD_FILE_BYTES: u64 = 1024;

#[derive(Debug, Args)]
pub struct ServeArgs {
    #[arg(long)]
    pub addr: Option<SocketAddr>,
    #[arg(long, conflicts_with = "cloud")]
    pub db: Option<PathBuf>,
    #[arg(long)]
    pub model_dir: Option<PathBuf>,
    /// Serve as the cloud: device-token auth, link endpoint, `cloud` device id.
    #[arg(long)]
    pub cloud: bool,
    #[arg(long, requires = "cloud")]
    pub data_dir: Option<PathBuf>,
    #[arg(long, requires = "cloud", env = "HIPPOCAMPUS_DATABASE_URL")]
    pub database_url: Option<String>,
    #[arg(long, requires = "cloud")]
    pub admin_password_file: Option<PathBuf>,
    /// Serve the cloud over HTTPS; needs --tls-host, or --tls-cert and --tls-key.
    #[arg(
        long,
        env = "HIPPOCAMPUS_TLS",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "true"
    )]
    pub tls: Option<String>,
    /// Private address or name devices use to reach the cloud; repeat for more.
    #[arg(
        long = "tls-host",
        env = "HIPPOCAMPUS_TLS_HOSTS",
        value_delimiter = ','
    )]
    pub tls_hosts: Vec<String>,
    #[command(flatten)]
    pub own: OwnCertArgs,
}

pub struct Resolved {
    pub addr: SocketAddr,
    pub db: PathBuf,
    pub model_dir: PathBuf,
    pub token: Option<TokenDigest>,
    pub cloud: Option<CloudLink>,
}

pub struct Secret(String);

impl Secret {
    fn options(&self) -> Result<PgConnectOptions, CliError> {
        self.0.parse().map_err(|_| CliError::InvalidDatabaseUrl)
    }

    fn redacted(&self) -> String {
        let Ok(opts) = self.0.parse::<PgConnectOptions>() else {
            return "postgres://***".to_owned();
        };
        format!(
            "postgres://***@{}:{}/{}",
            opts.get_host(),
            opts.get_port(),
            opts.get_database().unwrap_or_default()
        )
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.redacted())
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.redacted())
    }
}

#[derive(Debug)]
pub enum CloudEngine {
    Sqlite { db: PathBuf },
    Postgres { url: Secret },
}

impl CloudEngine {
    fn name(&self) -> &'static str {
        match self {
            Self::Sqlite { .. } => "sqlite",
            Self::Postgres { .. } => "postgres",
        }
    }
}

#[derive(Debug)]
pub struct CloudResolved {
    pub addr: SocketAddr,
    pub data_dir: PathBuf,
    pub engine: CloudEngine,
    pub model_dir: PathBuf,
    pub admin_password: Option<AdminPassword>,
    pub tls: Option<TlsMode>,
}

pub enum Mode {
    Local(Resolved),
    Cloud(CloudResolved),
}

impl ServeArgs {
    pub fn resolve(&self, config: &Config) -> Result<Mode, CliError> {
        if self.cloud {
            return self.resolve_cloud().map(Mode::Cloud);
        }
        TlsMode::refuse_without_cloud(self.tls.as_deref(), &self.tls_hosts, &self.own)?;
        let addr = self.addr.unwrap_or(config.local.addr);
        let token = config.local.token.as_deref().map(TokenDigest::of);
        if !addr.ip().is_loopback() && token.is_none() {
            return Err(CliError::NonLoopback(addr));
        }
        let db = match &self.db {
            Some(path) => path.clone(),
            None => config.db_path()?,
        };
        let model_dir = match &self.model_dir {
            Some(path) => path.clone(),
            None => config.model_dir_path()?,
        };
        Ok(Mode::Local(Resolved {
            addr,
            db,
            model_dir,
            token,
            cloud: config.cloud.clone(),
        }))
    }

    fn resolve_cloud(&self) -> Result<CloudResolved, CliError> {
        let addr = self.addr.ok_or(CliError::CloudArg("--addr"))?;
        let data_dir = self
            .data_dir
            .clone()
            .ok_or(CliError::CloudArg("--data-dir"))?;
        let tls = TlsMode::resolve(self.tls.as_deref(), &self.tls_hosts, &self.own)?;
        let engine = cloud_engine(self.database_url.as_deref(), &data_dir)?;
        let admin_password = self
            .admin_password_file
            .as_deref()
            .map(read_admin_password)
            .transpose()?;
        Ok(CloudResolved {
            addr,
            engine,
            model_dir: self
                .model_dir
                .clone()
                .unwrap_or_else(|| data_dir.join(CLOUD_MODEL_DIR)),
            data_dir,
            admin_password,
            tls,
        })
    }
}

pub fn cloud_engine(url: Option<&str>, data_dir: &Path) -> Result<CloudEngine, CliError> {
    let sqlite = || CloudEngine::Sqlite {
        db: data_dir.join(CLOUD_DB_FILE),
    };
    match url.filter(|u| !u.is_empty()) {
        None => Ok(sqlite()),
        Some(url) if url.starts_with("sqlite:") => Ok(sqlite()),
        Some(url) if url.starts_with("postgres://") || url.starts_with("postgresql://") => {
            let url = Secret(url.to_owned());
            url.options()?;
            Ok(CloudEngine::Postgres { url })
        }
        Some(url) => {
            let scheme = url.split_once(':').map_or("", |(scheme, _)| scheme);
            Err(CliError::EngineUnsupported(scheme.to_owned()))
        }
    }
}

fn read_admin_password(path: &Path) -> Result<AdminPassword, CliError> {
    let wrap = |source| CliError::AdminPasswordFile {
        path: path.to_owned(),
        source,
    };
    let len = std::fs::metadata(path).map_err(wrap)?.len();
    if len > MAX_PASSWORD_FILE_BYTES {
        return Err(wrap(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "file larger than 1 KiB",
        )));
    }
    let raw = std::fs::read_to_string(path).map_err(wrap)?;
    Ok(AdminPassword::parse(&raw)?)
}

pub fn prepare(args: &ServeArgs, file: &ConfigFile) -> Result<Mode, CliError> {
    if args.cloud {
        return args.resolve(&Config::default());
    }
    args.resolve(&file.load_or_default()?)
}

pub async fn boot_auth(
    store: &Arc<dyn CloudAuthStore>,
    data_dir: &Path,
    seed: Option<&AdminPassword>,
    out: &mut impl Write,
) -> Result<Arc<AuthService>, CliError> {
    let auth = Arc::new(AuthService::new(store.clone())?.with_password_file(seed.is_some()));
    match seed {
        Some(password) => {
            let changed = auth.adopt(password).await?;
            tracing::info!(admin = "from_file", changed, "first boot");
        }
        None => {
            if let Some(password) = auth.ensure().await? {
                write_banner(out, &password, data_dir)?;
                tracing::info!(admin = "created", "first boot");
            }
        }
    }
    Ok(auth)
}

fn load_engine(dir: &Path) -> Option<Arc<EmbeddingEngine>> {
    let paths = ModelManager::new(dir).verify().map_err(|e| match e {
        ModelError::Missing { .. } => "missing",
        ModelError::ChecksumMismatch { .. } => "checksum",
        ModelError::Io { .. } | ModelError::Download { .. } => "io",
    });
    let engine = paths.and_then(|p| EmbeddingEngine::load(&p).map_err(|_| "load"));
    match engine {
        Ok(engine) => Some(Arc::new(engine)),
        Err(reason) => {
            tracing::info!(reason, "semantic off");
            None
        }
    }
}

pub fn build_sync(
    link: Option<&CloudLink>,
    memory: &Arc<MemoryService>,
    storage: &Arc<dyn Storage>,
    db: &Path,
) -> Result<Option<Arc<SyncService>>, CliError> {
    let Some(link) = link else {
        return Ok(None);
    };
    let client = Arc::new(SyncClient::new(link)?);
    Ok(Some(Arc::new(SyncService::new(
        memory.clone(),
        storage.clone(),
        client,
        BlobStore::beside(db),
        SyncTiming::default(),
    ))))
}

pub(super) struct CloudStores {
    storage: Arc<dyn Storage>,
    pub(super) auth: Arc<dyn CloudAuthStore>,
    blobs: BlobStore,
}

fn cloud_blobs(engine: &CloudEngine, data_dir: &Path) -> BlobStore {
    match engine {
        CloudEngine::Sqlite { db } => BlobStore::beside(db),
        CloudEngine::Postgres { .. } => BlobStore::new(data_dir.join(CLOUD_BLOB_DIR)),
    }
}

pub(super) async fn open_cloud(
    engine: &CloudEngine,
    data_dir: &Path,
) -> Result<CloudStores, CliError> {
    match engine {
        CloudEngine::Sqlite { db } => {
            let sqlite = Arc::new(SqliteStorage::open_with(db, Role::Cloud).await?);
            Ok(CloudStores {
                storage: sqlite.clone(),
                auth: sqlite,
                blobs: cloud_blobs(engine, data_dir),
            })
        }
        CloudEngine::Postgres { url } => {
            let pg = Arc::new(PgStorage::connect(url.options()?).await?);
            Ok(CloudStores {
                storage: pg.clone(),
                auth: pg,
                blobs: cloud_blobs(engine, data_dir),
            })
        }
    }
}

enum Boot {
    Local(PathBuf, Option<CloudLink>),
    Cloud(PathBuf, CloudEngine, Option<AdminPassword>),
}

pub fn run(args: ServeArgs) -> Result<(), CliError> {
    let mode = if args.cloud {
        args.resolve(&Config::default())?
    } else {
        prepare(&args, &ConfigFile::default_location()?)?
    };
    let (addr, model_dir, token, boot, tls) = match mode {
        Mode::Local(r) => (
            r.addr,
            r.model_dir,
            r.token,
            Boot::Local(r.db, r.cloud),
            None,
        ),
        Mode::Cloud(r) => {
            let tls = r.tls.map(|mode| (r.data_dir.clone(), mode));
            let boot = Boot::Cloud(r.data_dir, r.engine, r.admin_password);
            (r.addr, r.model_dir, None, boot, tls)
        }
    };
    init_logging();
    // Before anything listens: a TLS failure must never leave a plain HTTP port.
    let tls = tls
        .map(|(data_dir, mode)| ServedTls::start(&data_dir, &mode))
        .transpose()?;
    let scheme = if tls.is_some() {
        Scheme::Https
    } else {
        Scheme::Http
    };
    let engine = load_engine(&model_dir);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let (storage, cloud_stores) = match &boot {
            Boot::Cloud(data_dir, engine, _) => {
                let stores = open_cloud(engine, data_dir).await?;
                tracing::info!(engine = engine.name(), "storage opened");
                (stores.storage.clone(), Some(stores))
            }
            Boot::Local(db, _) => {
                let sqlite = SqliteStorage::open_with(db, Role::Device).await?;
                (Arc::new(sqlite) as Arc<dyn Storage>, None)
            }
        };
        let version = index_version();
        let indexed = engine.is_some();
        let semantic = Arc::new(SemanticService::open(storage.as_ref(), engine, &version).await?);
        let blobs = match &boot {
            Boot::Cloud(data_dir, engine, _) => cloud_blobs(engine, data_dir),
            Boot::Local(db, _) => BlobStore::beside(db),
        };
        let memory = Arc::new(
            MemoryService::open(storage.clone(), semantic.clone())
                .await?
                .with_blobs(blobs),
        );
        memory.purge_if_pending().await;
        let capture = match &boot {
            Boot::Local(db, _) => {
                let capture = Arc::new(CaptureService::new(memory.clone(), spool_dir(db)));
                let startup = capture.clone();
                tokio::spawn(async move {
                    startup.drain().await;
                });
                Some(capture)
            }
            Boot::Cloud(..) => None,
        };
        let recall = Arc::new(RecallService::open(storage.clone(), semantic.clone()).await?);
        let listener = TcpListener::bind(addr).await?;
        let port = listener.local_addr()?.port();
        let cloud_auth = match (&boot, &cloud_stores) {
            (Boot::Cloud(dir, _, seed), Some(stores)) => {
                Some(boot_auth(&stores.auth, dir, seed.as_ref(), &mut std::io::stderr()).await?)
            }
            _ => None,
        };
        let assets = WebAssets::embedded();
        tracing::info!(
            port,
            version = env!("CARGO_PKG_VERSION"),
            mode = if cloud_auth.is_some() {
                "cloud"
            } else {
                "local"
            },
            auth = cloud_auth.is_some() || token.is_some(),
            loopback = addr.ip().is_loopback(),
            unspecified = addr.ip().is_unspecified(),
            web_ui = assets.index().is_some(),
            "serving"
        );
        let shutdown = CancellationToken::new();
        tokio::spawn(wait_for_signal(shutdown.clone()));
        let indexer = indexed.then(|| {
            Indexer::new(storage.clone(), semantic.clone(), version).spawn(shutdown.clone())
        });
        let sync = match &boot {
            Boot::Local(db, link) => build_sync(link.as_ref(), &memory, &storage, db)?,
            Boot::Cloud(..) => None,
        };
        let sync_handle = sync.clone().map(|s| s.spawn(shutdown.clone()));
        let authority = tls.as_ref().and_then(|tls| tls.authority.clone());
        let router = match (cloud_auth, cloud_stores) {
            (Some(auth), Some(stores)) => CloudApi {
                memory,
                recall,
                auth,
                storage: storage.clone(),
                blobs: stores.blobs,
                assets: WebAssets::embedded(),
                scheme,
                authority,
            }
            .router(&shutdown),
            _ => api::router(
                memory,
                recall,
                capture.unwrap_or_else(|| unreachable!("local boot builds the capture service")),
                Access {
                    port,
                    bind: addr.ip(),
                    token: token.clone(),
                },
                LocalSync {
                    service: sync,
                    storage: storage.clone(),
                },
                Arc::new(SettingsService::new(
                    ConfigFile::default_location()?,
                    token.clone(),
                )),
                &shutdown,
            ),
        };
        let (served, renewal) = match tls {
            Some(tls) => {
                let listener = TlsListener::new(listener, tls.config, TlsLimits::default());
                let renewal = tls
                    .renewal
                    .map(|renewal| renewal.spawn(CHECK_EVERY, shutdown.clone()));
                let served = serve_tls(listener, router, shutdown.clone()).await;
                (served, renewal)
            }
            None => (api::serve(listener, router, shutdown.clone()).await, None),
        };
        shutdown.cancel();
        if let Some(handle) = renewal {
            let _ = handle.await;
        }
        if let Some(handle) = indexer {
            let _ = handle.await;
        }
        if let Some(handle) = sync_handle {
            let _ = handle.await;
        }
        storage.close().await;
        tracing::info!("stopped");
        Ok(served?)
    })
}

async fn wait_for_signal(shutdown: CancellationToken) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
    shutdown.cancel();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::auth::generate_token;
    use clap::Parser;

    fn args(addr: Option<&str>) -> ServeArgs {
        ServeArgs {
            addr: addr.map(|a| a.parse().unwrap()),
            db: None,
            model_dir: None,
            cloud: false,
            data_dir: None,
            database_url: None,
            admin_password_file: None,
            tls: None,
            tls_hosts: Vec::new(),
            own: OwnCertArgs::default(),
        }
    }

    fn cloud_args(addr: Option<&str>, data_dir: Option<&str>) -> ServeArgs {
        ServeArgs {
            cloud: true,
            data_dir: data_dir.map(PathBuf::from),
            ..args(addr)
        }
    }

    fn local(args: &ServeArgs, config: &Config) -> Result<Resolved, CliError> {
        match args.resolve(config)? {
            Mode::Local(r) => Ok(r),
            Mode::Cloud(_) => panic!("expected local mode"),
        }
    }

    fn tokened() -> (Config, String) {
        let token = generate_token().unwrap();
        let mut config = Config::default();
        config.local.token = Some(token.clone());
        (config, token)
    }

    #[test]
    fn non_loopback_needs_a_token() {
        let none = Config::default();
        let err = local(&args(Some("0.0.0.0:0")), &none).err().unwrap();
        assert!(matches!(err, CliError::NonLoopback(_)));
        assert!(err.to_string().contains("config set local.auth token"));
        assert!(local(&args(Some("127.0.0.1:0")), &none).is_ok());
        assert!(local(&args(Some("[::1]:0")), &none).is_ok());
        let mut non_loopback = Config::default();
        non_loopback.local.addr = "0.0.0.0:7473".parse().unwrap();
        assert!(local(&args(None), &non_loopback).is_err());
        let (config, token) = tokened();
        let resolved = local(&args(Some("0.0.0.0:0")), &config).unwrap();
        assert!(resolved.token.unwrap().matches(&token));
    }

    #[test]
    fn flag_beats_config_beats_default() {
        let default = local(&args(None), &Config::default()).unwrap();
        assert_eq!(default.addr, crate::schemas::config::DEFAULT_ADDR);
        assert!(default.db.ends_with("hippocampus/hippocampus.db"));
        assert!(default.model_dir.ends_with("hippocampus/model"));
        assert!(default.token.is_none());

        let config = Config {
            db: Some(PathBuf::from("cfg.db")),
            model_dir: Some(PathBuf::from("cfg-model")),
            ..Config::default()
        };
        let from_config = local(&args(None), &config).unwrap();
        assert_eq!(from_config.db, PathBuf::from("cfg.db"));
        assert_eq!(from_config.model_dir, PathBuf::from("cfg-model"));

        let flags = ServeArgs {
            db: Some(PathBuf::from("x.db")),
            model_dir: Some(PathBuf::from("m")),
            ..args(Some("127.0.0.1:9"))
        };
        let resolved = local(&flags, &config).unwrap();
        assert_eq!(resolved.addr.port(), 9);
        assert_eq!(resolved.db, PathBuf::from("x.db"));
        assert_eq!(resolved.model_dir, PathBuf::from("m"));
    }

    #[test]
    fn prepare_fails_closed_on_a_broken_config() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.json");
        std::fs::write(&path, b"{not json").unwrap();
        let file = ConfigFile::at(&path);
        assert!(matches!(
            prepare(&args(None), &file),
            Err(CliError::Config(_))
        ));
        let missing = ConfigFile::at(dir.path().join("none.json"));
        assert!(prepare(&args(None), &missing).is_ok());
    }

    #[test]
    fn missing_model_dir_is_semantic_off() {
        assert!(load_engine(Path::new("/nonexistent/hippocampus-model")).is_none());
    }

    #[test]
    fn cloud_requires_addr_and_data_dir() {
        let config = Config::default();
        assert!(matches!(
            cloud_args(None, Some("/d")).resolve(&config),
            Err(CliError::CloudArg("--addr"))
        ));
        assert!(matches!(
            cloud_args(Some("0.0.0.0:7474"), None).resolve(&config),
            Err(CliError::CloudArg("--data-dir"))
        ));
        let Mode::Cloud(r) = cloud_args(Some("0.0.0.0:7474"), Some("/d"))
            .resolve(&config)
            .unwrap()
        else {
            panic!("expected cloud mode");
        };
        assert!(
            matches!(&r.engine, CloudEngine::Sqlite { db } if db == Path::new("/d/hippocampus.db"))
        );
        assert_eq!(r.model_dir, PathBuf::from("/d/model"));
    }

    #[test]
    fn cloud_ignores_local_token() {
        let (config, _) = tokened();
        let mut loopback_only = config.clone();
        loopback_only.local.addr = "127.0.0.1:1".parse().unwrap();
        for config in [config, loopback_only, Config::default()] {
            let mode = cloud_args(Some("0.0.0.0:7474"), Some("/d"))
                .resolve(&config)
                .unwrap();
            assert!(matches!(mode, Mode::Cloud(r) if r.addr.port() == 7474));
        }
    }

    fn with_url(url: &str) -> ServeArgs {
        ServeArgs {
            database_url: Some(url.to_owned()),
            ..cloud_args(Some("127.0.0.1:0"), Some("/d"))
        }
    }

    fn resolved(args: &ServeArgs) -> Result<CloudResolved, CliError> {
        match args.resolve(&Config::default())? {
            Mode::Cloud(r) => Ok(r),
            Mode::Local(_) => panic!("expected cloud mode"),
        }
    }

    const PG_URL: &str = "postgres://hippo:s3cret-pw@db.lan:5433/memory";

    #[test]
    fn cloud_resolves_postgres() {
        for url in [PG_URL, "postgresql://hippo:s3cret-pw@db.lan:5433/memory"] {
            let r = resolved(&with_url(url)).unwrap();
            assert!(matches!(r.engine, CloudEngine::Postgres { .. }), "{url}");
        }
        assert!(matches!(
            resolved(&with_url("postgres://hippo@db.lan:99999999/memory")),
            Err(CliError::InvalidDatabaseUrl)
        ));
    }

    #[test]
    fn cloud_resolves_sqlite_default() {
        for args in [
            cloud_args(Some("127.0.0.1:0"), Some("/d")),
            with_url("sqlite:/d/x.db"),
        ] {
            let r = resolved(&args).unwrap();
            assert!(
                matches!(&r.engine, CloudEngine::Sqlite { db } if db == Path::new("/d/hippocampus.db"))
            );
        }
    }

    #[test]
    fn cloud_rejects_unknown_scheme() {
        let err = resolved(&with_url("mysql://root:s3cret-pw@h/db")).unwrap_err();
        assert!(matches!(&err, CliError::EngineUnsupported(s) if s == "mysql"));
        assert!(!err.to_string().contains("s3cret-pw"));
    }

    #[test]
    fn database_url_redacted() {
        let r = resolved(&with_url(PG_URL)).unwrap();
        let CloudEngine::Postgres { url } = &r.engine else {
            panic!("expected postgres");
        };
        for text in [
            format!("{url:?}"),
            format!("{url}"),
            format!("{r:?}"),
            format!("{:?}", r.engine),
        ] {
            assert!(!text.contains("s3cret-pw"), "{text}");
        }
        assert_eq!(url.to_string(), "postgres://***@db.lan:5433/memory");
        assert_eq!(format!("{url:?}"), "postgres://***@db.lan:5433/memory");
    }

    #[test]
    fn blob_root_under_data_dir_pg() {
        let pg = CloudEngine::Postgres {
            url: Secret(PG_URL.to_owned()),
        };
        let sqlite = CloudEngine::Sqlite {
            db: PathBuf::from("/d/hippocampus.db"),
        };
        assert_eq!(
            cloud_blobs(&pg, Path::new("/d")).root(),
            Path::new("/d/blobs")
        );
        assert_eq!(
            cloud_blobs(&sqlite, Path::new("/d")).root(),
            Path::new("/d/blobs")
        );
    }

    #[derive(Debug, Parser)]
    struct Wrap {
        #[command(flatten)]
        serve: ServeArgs,
    }

    #[test]
    fn cloud_conflicts_with_db_flag() {
        let base = ["x", "--cloud", "--addr", "127.0.0.1:0", "--data-dir", "/d"];
        assert!(Wrap::try_parse_from(base).is_ok());
        let argv: Vec<_> = base.iter().chain(["--db", "/x.db"].iter()).collect();
        assert!(Wrap::try_parse_from(argv).is_err());
        let argv: Vec<_> = base.iter().chain(["--model-dir", "/m"].iter()).collect();
        assert!(Wrap::try_parse_from(argv).is_ok());
        assert!(Wrap::try_parse_from(["x", "--data-dir", "/d"]).is_err());
    }

    #[tokio::test]
    async fn serve_spawns_sync_only_when_linked() {
        let dir = tempfile::TempDir::new().unwrap();
        let db_path = dir.path().join("h.db");
        let storage: Arc<dyn Storage> = Arc::new(SqliteStorage::open(&db_path).await.unwrap());
        let memory = Arc::new(
            MemoryService::open(storage.clone(), Arc::new(SemanticService::off()))
                .await
                .unwrap(),
        );
        assert!(
            build_sync(None, &memory, &storage, &db_path)
                .unwrap()
                .is_none()
        );
        let link = CloudLink {
            url: "http://127.0.0.1:1".to_owned(),
            token: format!("hpd_{}", "a".repeat(64)),
            token_id: uuid::Uuid::nil(),
            authority: None,
        };
        assert!(
            build_sync(Some(&link), &memory, &storage, &db_path)
                .unwrap()
                .is_some()
        );
        let bad = CloudLink {
            url: "not a url".to_owned(),
            ..link
        };
        assert!(matches!(
            build_sync(Some(&bad), &memory, &storage, &db_path),
            Err(CliError::CloudUrl(_))
        ));
        storage.close().await;
    }

    #[tokio::test]
    async fn banner_printed_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = dir.path().join("h.db");
        let mut outputs = Vec::new();
        for _ in 0..2 {
            let storage = Arc::new(SqliteStorage::open_with(&db, Role::Cloud).await.unwrap());
            let store: Arc<dyn CloudAuthStore> = storage.clone();
            let mut out = Vec::new();
            boot_auth(&store, dir.path(), None, &mut out).await.unwrap();
            storage.close().await;
            outputs.push(String::from_utf8(out).unwrap());
        }
        assert!(outputs[0].contains("admin password (shown once)"));
        assert!(outputs[1].is_empty());
    }

    #[test]
    fn cloud_accepts_model_dir() {
        let r = resolved(&ServeArgs {
            model_dir: Some(PathBuf::from("/opt/m")),
            ..cloud_args(Some("127.0.0.1:0"), Some("/d"))
        })
        .unwrap();
        assert_eq!(r.model_dir, PathBuf::from("/opt/m"));
        let default = resolved(&cloud_args(Some("127.0.0.1:0"), Some("/d"))).unwrap();
        assert_eq!(default.model_dir, PathBuf::from("/d/model"));
    }

    #[test]
    fn cloud_empty_url_is_sqlite() {
        let r = resolved(&with_url("")).unwrap();
        assert!(matches!(r.engine, CloudEngine::Sqlite { .. }));
    }

    fn with_file(path: &Path) -> ServeArgs {
        ServeArgs {
            admin_password_file: Some(path.to_owned()),
            ..cloud_args(Some("127.0.0.1:0"), Some("/d"))
        }
    }

    #[test]
    fn admin_password_file_parsed() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("pw");
        std::fs::write(&path, "abcdefghjkmnpqrstuvw\n").unwrap();
        let r = resolved(&with_file(&path)).unwrap();
        assert_eq!(r.admin_password.unwrap().core(), "abcdefghjkmnpqrstuvw");
        assert!(
            resolved(&cloud_args(Some("127.0.0.1:0"), Some("/d")))
                .unwrap()
                .admin_password
                .is_none()
        );
    }

    #[test]
    fn admin_password_file_rejects() {
        let dir = tempfile::TempDir::new().unwrap();
        let missing = resolved(&with_file(&dir.path().join("none"))).unwrap_err();
        assert!(matches!(missing, CliError::AdminPasswordFile { .. }));
        let big = dir.path().join("big");
        std::fs::write(&big, "a".repeat(2048)).unwrap();
        assert!(matches!(
            resolved(&with_file(&big)).unwrap_err(),
            CliError::AdminPasswordFile { .. }
        ));
        let short = dir.path().join("short");
        std::fs::write(&short, "abcdefghij").unwrap();
        assert!(matches!(
            resolved(&with_file(&short)).unwrap_err(),
            CliError::AdminPassword(_)
        ));
    }

    #[test]
    fn admin_password_file_requires_cloud() {
        assert!(Wrap::try_parse_from(["x", "--admin-password-file", "/p"]).is_err());
        assert!(
            Wrap::try_parse_from([
                "x",
                "--cloud",
                "--addr",
                "127.0.0.1:0",
                "--data-dir",
                "/d",
                "--admin-password-file",
                "/p"
            ])
            .is_ok()
        );
    }

    #[tokio::test]
    async fn banner_skipped_with_seed() {
        let dir = tempfile::TempDir::new().unwrap();
        let storage = Arc::new(
            SqliteStorage::open_with(&dir.path().join("h.db"), Role::Cloud)
                .await
                .unwrap(),
        );
        let store: Arc<dyn CloudAuthStore> = storage.clone();
        let seed = AdminPassword::parse("abcdefghjkmnpqrstuvw").unwrap();
        let mut out = Vec::new();
        let auth = boot_auth(&store, dir.path(), Some(&seed), &mut out)
            .await
            .unwrap();
        assert!(out.is_empty());
        auth.link(seed.core(), "laptop").await.unwrap();
        storage.close().await;
    }
}
