use std::fmt;
use std::fs::File;
use std::io;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::domain::{CloudUrl, TransportError, UrlError, std_resolve};
use crate::schemas::config::CloudLink;
use crate::schemas::{
    BlobsMissingRequest, BlobsMissingResponse, ErrorBody, MAX_BLOB_BYTES, MarkerResponse,
    PullResponse, PushRequest, PushResponse, SyncErrorKind, WIRE_V,
};
use crate::storage::StorageError;
use crate::sync::ApplyError;
use crate::sync::trust::{CloudTrust, certificate_error};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const GLOBAL_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;

type Resolver = Arc<dyn Fn(&str, u16) -> io::Result<Vec<IpAddr>> + Send + Sync>;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("transport refused: {0}")]
    Transport(#[from] TransportError),
    #[error("cloud unreachable (status {status:?})")]
    Unreachable { status: Option<u16> },
    #[error("cloud certificate is not trusted")]
    Certificate,
    #[error("cloud rejected the device token")]
    Unauthorized,
    #[error("cloud rejected the request (status {status})")]
    Rejected { status: u16 },
    #[error("cloud needs a different hippocampus version")]
    Unsupported,
    #[error("request exceeds the cloud's size limit")]
    TooLarge,
    #[error("unexpected cloud answer (status {status:?})")]
    Protocol { status: Option<u16> },
    #[error("cannot apply pulled changes: {0}")]
    Apply(#[from] ApplyError),
    #[error("local storage failure: {0}")]
    Storage(#[from] StorageError),
}

impl SyncError {
    pub fn kind(&self) -> SyncErrorKind {
        match self {
            SyncError::Transport(_) => SyncErrorKind::Transport,
            SyncError::Unreachable { .. } => SyncErrorKind::Unreachable,
            SyncError::Certificate => SyncErrorKind::Certificate,
            SyncError::Unauthorized => SyncErrorKind::Unauthorized,
            SyncError::Rejected { .. } => SyncErrorKind::Rejected,
            SyncError::Unsupported | SyncError::Apply(ApplyError::Unsupported { .. }) => {
                SyncErrorKind::Unsupported
            }
            SyncError::TooLarge => SyncErrorKind::TooLarge,
            SyncError::Protocol { .. } => SyncErrorKind::Protocol,
            SyncError::Apply(ApplyError::Storage(_)) | SyncError::Storage(_) => {
                SyncErrorKind::Storage
            }
            SyncError::Apply(_) => SyncErrorKind::Apply,
        }
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            SyncError::Unreachable { status } | SyncError::Protocol { status } => *status,
            SyncError::Rejected { status } => Some(*status),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PutOutcome {
    Stored,
    Refused(u16),
}

pub struct SyncClient {
    url: CloudUrl,
    token: String,
    agent: ureq::Agent,
    resolver: Resolver,
}

impl fmt::Debug for SyncClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncClient")
            .field("url", &self.url)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl SyncClient {
    pub fn new(link: &CloudLink) -> Result<Self, UrlError> {
        Self::with_resolver(link, std_resolve)
    }

    pub fn with_resolver<R>(link: &CloudLink, resolver: R) -> Result<Self, UrlError>
    where
        R: Fn(&str, u16) -> io::Result<Vec<IpAddr>> + Send + Sync + 'static,
    {
        Self::build(link, &CloudTrust::of(link), Arc::new(resolver))
    }

    pub fn with_trust(link: &CloudLink, trust: &CloudTrust) -> Result<Self, UrlError> {
        Self::build(link, trust, Arc::new(std_resolve))
    }

    fn build(link: &CloudLink, trust: &CloudTrust, resolver: Resolver) -> Result<Self, UrlError> {
        Ok(Self {
            url: CloudUrl::parse(&link.url)?,
            token: link.token.clone(),
            agent: trust.agent(Some(CONNECT_TIMEOUT), GLOBAL_TIMEOUT),
            resolver,
        })
    }

    pub fn url(&self) -> String {
        self.url.to_string()
    }

    pub fn push(&self, req: &PushRequest) -> Result<PushResponse, SyncError> {
        self.url.check_transport(&*self.resolver)?;
        let body = serde_json::to_string(req).map_err(StorageError::Json)?;
        let response = self
            .agent
            .post(format!("{}/v1/changes", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .send(body)
            .map_err(transport)?;
        let reply: PushResponse = read_reply(response)?;
        check_version(reply.v)?;
        Ok(reply)
    }

    pub fn pull(&self, after: i64) -> Result<PullResponse, SyncError> {
        self.url.check_transport(&*self.resolver)?;
        let response = self
            .agent
            .get(format!("{}/v1/changes?after={after}", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .map_err(transport)?;
        let reply: PullResponse = read_reply(response)?;
        check_version(reply.v)?;
        Ok(reply)
    }

    pub fn blobs_missing(&self, hashes: &[String]) -> Result<Vec<String>, SyncError> {
        self.url.check_transport(&*self.resolver)?;
        let request = BlobsMissingRequest {
            v: WIRE_V,
            sha256: hashes.to_vec(),
        };
        let body = serde_json::to_string(&request).map_err(StorageError::Json)?;
        let response = self
            .agent
            .post(format!("{}/v1/blobs/missing", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .send(body)
            .map_err(transport)?;
        let reply: BlobsMissingResponse = read_reply(response)?;
        check_version(reply.v)?;
        Ok(reply.missing)
    }

    pub fn put_blob(&self, sha256: &str, file: &Path) -> Result<PutOutcome, SyncError> {
        self.url.check_transport(&*self.resolver)?;
        let Ok(file) = File::open(file) else {
            return Ok(PutOutcome::Refused(0));
        };
        let response = self
            .agent
            .put(format!("{}/v1/blobs/{sha256}", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/octet-stream")
            .send(&file)
            .map_err(transport)?;
        match response.status().as_u16() {
            204 => Ok(PutOutcome::Stored),
            401 => Err(SyncError::Unauthorized),
            status @ 500..=599 => Err(SyncError::Unreachable {
                status: Some(status),
            }),
            status => Ok(PutOutcome::Refused(status)),
        }
    }

    pub fn get_blob(&self, sha256: &str) -> Result<Option<Vec<u8>>, SyncError> {
        self.url.check_transport(&*self.resolver)?;
        let mut response = self
            .agent
            .get(format!("{}/v1/blobs/{sha256}", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .map_err(transport)?;
        match response.status().as_u16() {
            200 => response
                .body_mut()
                .with_config()
                .limit(MAX_BLOB_BYTES as u64)
                .read_to_vec()
                .map(Some)
                .map_err(|_| SyncError::Unreachable { status: Some(200) }),
            404 => Ok(None),
            401 => Err(SyncError::Unauthorized),
            status @ 500..=599 => Err(SyncError::Unreachable {
                status: Some(status),
            }),
            status => Err(SyncError::Protocol {
                status: Some(status),
            }),
        }
    }

    pub fn marker(&self, name: &str) -> Result<bool, SyncError> {
        self.url.check_transport(&*self.resolver)?;
        let response = self
            .agent
            .get(format!("{}/v1/markers/{name}", self.url))
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .map_err(transport)?;
        let reply: MarkerResponse = read_reply(response)?;
        check_version(reply.v)?;
        Ok(reply.present)
    }
}

fn transport(error: ureq::Error) -> SyncError {
    match certificate_error(&error) {
        Some(_) => SyncError::Certificate,
        None => SyncError::Unreachable { status: None },
    }
}

fn check_version(v: u8) -> Result<(), SyncError> {
    if v == WIRE_V {
        Ok(())
    } else {
        Err(SyncError::Unsupported)
    }
}

fn read_reply<T: serde::de::DeserializeOwned>(
    mut response: ureq::http::Response<ureq::Body>,
) -> Result<T, SyncError> {
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_string()
        .map_err(|_| SyncError::Unreachable {
            status: Some(status),
        })?;
    if status == 200 {
        return serde_json::from_str(&text).map_err(|_| SyncError::Protocol {
            status: Some(status),
        });
    }
    let error = serde_json::from_str::<ErrorBody>(&text)
        .map(|b| b.error)
        .unwrap_or_default();
    Err(match status {
        401 => SyncError::Unauthorized,
        409 => SyncError::Rejected { status },
        413 => SyncError::TooLarge,
        422 if error == "unsupported" => SyncError::Unsupported,
        422 => SyncError::Rejected { status },
        500..=599 => SyncError::Unreachable {
            status: Some(status),
        },
        _ => SyncError::Protocol {
            status: Some(status),
        },
    })
}
