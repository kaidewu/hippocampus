use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use hippocampus::api::CloudApi;
use hippocampus::api::Scheme;
use hippocampus::api::tls::{TlsLimits, TlsListener, serve_tls, server_config};
use hippocampus::api::web::WebAssets;
use hippocampus::domain::AuthorityCert;
use hippocampus::domain::TlsHost;
use hippocampus::services::{
    CertificateAuthority, MemoryService, RecallService, SemanticService, ServerIdentity,
};
use hippocampus::storage::blob::BlobStore;
use rustls::ServerConfig;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;
use time::{Duration, OffsetDateTime};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use ureq::http::Uri;
use ureq::tls::{Certificate, RootCerts, TlsConfig};
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use super::web::WebReply;
use super::{FixtureDist, TestCloud};

/// 2027-03-01T00:00:00Z plus the given days.
pub fn day(days: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_803_859_200).unwrap() + Duration::days(days)
}

pub fn hosts(raw: &[&str]) -> BTreeSet<TlsHost> {
    raw.iter().map(|h| TlsHost::parse(h).unwrap()).collect()
}

pub fn certificate(path: &Path) -> CertificateDer<'static> {
    CertificateDer::from_pem_slice(&fs::read(path).unwrap()).unwrap()
}

/// Every file under `dir`, by path relative to it.
pub fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(dir).unwrap().display().to_string();
                files.insert(name, fs::read(&path).unwrap_or_default());
            }
        }
    }
    files
}

/// A blocking client that trusts only `root` and connects to `addr` whatever the URL says.
pub fn agent(root: &CertificateDer<'_>, addr: SocketAddr) -> ureq::Agent {
    let roots = RootCerts::new_with_certs(&[Certificate::from_der(root).to_owned()]);
    let config = ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().root_certs(roots).build())
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .http_status_as_error(false)
        .proxy(None)
        .build();
    ureq::Agent::with_parts(config, DefaultConnector::default(), Pinned(addr))
}

#[derive(Debug)]
struct Pinned(SocketAddr);

impl Resolver for Pinned {
    fn resolve(
        &self,
        _: &Uri,
        _: &ureq::config::Config,
        _: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut addrs = self.empty();
        addrs.push(self.0);
        Ok(addrs)
    }
}

/// A second front for `cloud`'s data, served over TLS as `cloud.lan`.
pub struct TlsCloud {
    pub agent: ureq::Agent,
    pub port: u16,
    _front: Front,
    _tls_dir: tempfile::TempDir,
}

pub async fn spawn_tls_web(cloud: &TestCloud) -> TlsCloud {
    let dir = tempfile::tempdir().unwrap();
    let authority = CertificateAuthority::open(
        dir.path(),
        &hosts(&["cloud.lan"]),
        OffsetDateTime::now_utc(),
    )
    .unwrap();
    let front = spawn_front(cloud, authority.identity(), Some(authority.root().clone())).await;
    TlsCloud {
        agent: agent(&certificate(&dir.path().join("tls/root.crt")), front.addr),
        port: front.addr.port(),
        _front: front,
        _tls_dir: dir,
    }
}

/// The cloud's router over TLS with the given certificate, on a loopback port.
pub struct Front {
    pub addr: SocketAddr,
    config: watch::Sender<Arc<ServerConfig>>,
    shutdown: CancellationToken,
}

impl Front {
    /// Later handshakes get this certificate; the port stays.
    pub fn serve(&self, identity: &ServerIdentity) {
        self.config.send_replace(server_config(identity).unwrap());
    }
}

impl Drop for Front {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

pub async fn spawn_front(
    cloud: &TestCloud,
    identity: &ServerIdentity,
    authority: Option<AuthorityCert>,
) -> Front {
    let semantic = Arc::new(SemanticService::off());
    let memory = MemoryService::open(cloud.storage.clone(), semantic.clone())
        .await
        .unwrap();
    let recall = RecallService::open(cloud.storage.clone(), semantic)
        .await
        .unwrap();
    let shutdown = CancellationToken::new();
    let router = CloudApi {
        memory: Arc::new(memory),
        recall: Arc::new(recall),
        auth: cloud.auth.clone(),
        storage: cloud.storage.clone(),
        blobs: BlobStore::beside(&cloud.dir.join("h.db")),
        assets: WebAssets::new(FixtureDist::get),
        scheme: Scheme::Https,
        authority,
    }
    .router(&shutdown);
    let (config, served) = watch::channel(server_config(identity).unwrap());
    let tcp = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .unwrap();
    let addr = tcp.local_addr().unwrap();
    let listener = TlsListener::new(tcp, served, TlsLimits::default());
    tokio::spawn(serve_tls(listener, router, shutdown.clone()));
    Front {
        addr,
        config,
        shutdown,
    }
}

impl TlsCloud {
    pub async fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, &str)],
        body: Option<&str>,
    ) -> WebReply {
        let mut request = ureq::http::Request::builder().method(method).uri(url);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let body = body.unwrap_or_default().as_bytes().to_vec();
        let request = request.body(body).unwrap();
        let agent = self.agent.clone();
        tokio::task::spawn_blocking(move || {
            let mut response = agent.run(request).unwrap();
            WebReply {
                status: response.status().as_u16(),
                headers: response.headers().clone(),
                body: response.body_mut().read_to_vec().unwrap(),
            }
        })
        .await
        .unwrap()
    }
}
