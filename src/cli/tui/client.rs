use std::net::SocketAddr;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::cli::sync::{Verb, is_down, local_call};
use crate::schemas::{
    ConfigSet, ConfigSetResponse, ConfigView, DismissRequest, DismissResponse, ErrorBody,
    LibraryDoc, LibraryNode, ListPage, LosersView, ReadOutput, SearchResponse, SyncNowResponse,
    SyncStatus,
};

const READ_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
const SYNC_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejection {
    pub status: u16,
    pub code: String,
}

impl Rejection {
    pub fn message(&self) -> String {
        match self.code.as_str() {
            "unknown_timezone" => {
                "unknown timezone; use an IANA name such as Europe/Madrid (case-sensitive)".into()
            }
            "invalid_value" => "value not accepted".into(),
            "needs_token" => "cannot turn auth off while bound to a non-loopback address".into(),
            "not_linked" => "not linked; run hippocampus cloud link <url>".into(),
            "unknown_handle" => "not found".into(),
            "forgotten" => "this item was forgotten".into(),
            "unsupported" => "the service does not support this request".into(),
            "unavailable" => "the service storage is unavailable".into(),
            "invalid" => "the service rejected the request".into(),
            _ => format!("the service answered {} ({})", self.status, self.code),
        }
    }
}

impl std::fmt::Display for Rejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum ClientError {
    #[error(
        "service is not running; start it with hippocampus serve or hippocampus service install"
    )]
    Down,
    #[error("the service rejected the local token; restart hippocampus tui after changing it")]
    Unauthorized,
    #[error("the running service is older than this CLI; restart it")]
    TooOld,
    #[error("{0}")]
    Rejected(Rejection),
    #[error("cannot talk to the service")]
    Transport,
    #[error("the service answer is unreadable")]
    Decode,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Name,
    Newest,
    Oldest,
}

impl Sort {
    fn as_str(self) -> &'static str {
        match self {
            Sort::Name => "name",
            Sort::Newest => "newest",
            Sort::Oldest => "oldest",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchQuery {
    pub q: String,
    pub node_type: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeQuery {
    pub node_type: Option<String>,
    pub sort: Sort,
    pub after: Option<String>,
    pub before: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocQuery {
    pub sort: Sort,
    pub after: Option<String>,
    pub before: Option<String>,
}

fn pairs<'a>(items: &'a [(&'static str, Option<&'a str>)]) -> Vec<(&'static str, &'a str)> {
    items
        .iter()
        .filter_map(|(k, v)| v.map(|v| (*k, v)))
        .collect()
}

pub struct ServiceClient {
    addr: SocketAddr,
    token: Option<String>,
}

impl ServiceClient {
    pub fn new(addr: SocketAddr, token: Option<String>) -> Self {
        Self { addr, token }
    }

    fn call<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        verb: Verb<'_, B>,
        query: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<T, ClientError> {
        let (status, text) =
            local_call(self.addr, self.token.as_deref(), path, verb, query, timeout).map_err(
                |e| {
                    if is_down(&e) {
                        ClientError::Down
                    } else {
                        ClientError::Transport
                    }
                },
            )?;
        match status {
            200 => serde_json::from_str(&text).map_err(|_| ClientError::Decode),
            401 => Err(ClientError::Unauthorized),
            404 if serde_json::from_str::<ErrorBody>(&text).is_err() => Err(ClientError::TooOld),
            status => Err(match serde_json::from_str::<ErrorBody>(&text) {
                Ok(body) => ClientError::Rejected(Rejection {
                    status,
                    code: body.error,
                }),
                Err(_) => ClientError::Transport,
            }),
        }
    }

    fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T, ClientError> {
        self.call(path, Verb::<()>::Get, query, READ_TIMEOUT)
    }

    pub fn status(&self) -> Result<SyncStatus, ClientError> {
        self.get("/v1/sync/status", &[])
    }

    pub fn sync_now(&self) -> Result<SyncNowResponse, ClientError> {
        self.call("/v1/sync/now", Verb::<()>::Post(None), &[], SYNC_TIMEOUT)
    }

    pub fn search(&self, query: &SearchQuery) -> Result<SearchResponse, ClientError> {
        let items = [
            ("q", Some(query.q.as_str())),
            ("type", query.node_type.as_deref()),
        ];
        self.get("/v1/search", &pairs(&items))
    }

    pub fn nodes(&self, query: &NodeQuery) -> Result<ListPage<LibraryNode>, ClientError> {
        let items = [
            ("type", query.node_type.as_deref()),
            ("sort", Some(query.sort.as_str())),
            ("after", query.after.as_deref()),
            ("before", query.before.as_deref()),
        ];
        self.get("/v1/library/nodes", &pairs(&items))
    }

    pub fn documents(&self, query: &DocQuery) -> Result<ListPage<LibraryDoc>, ClientError> {
        let items = [
            ("sort", Some(query.sort.as_str())),
            ("after", query.after.as_deref()),
            ("before", query.before.as_deref()),
        ];
        self.get("/v1/library/documents", &pairs(&items))
    }

    pub fn read(&self, handle: &str, offset: Option<u32>) -> Result<ReadOutput, ClientError> {
        let offset = offset.map(|o| o.to_string());
        let items = [("handle", Some(handle)), ("offset", offset.as_deref())];
        self.get("/v1/read", &pairs(&items))
    }

    pub fn losers(&self) -> Result<LosersView, ClientError> {
        self.get("/v1/persona/losers", &[])
    }

    pub fn dismiss(&self, request: &DismissRequest) -> Result<DismissResponse, ClientError> {
        self.call(
            "/v1/persona/losers/dismiss",
            Verb::Post(Some(request)),
            &[],
            WRITE_TIMEOUT,
        )
    }

    pub fn config(&self) -> Result<ConfigView, ClientError> {
        self.get("/v1/config", &[])
    }

    pub fn set_config(&self, set: &ConfigSet) -> Result<ConfigSetResponse, ClientError> {
        self.call("/v1/config", Verb::Put(set), &[], WRITE_TIMEOUT)
    }
}
