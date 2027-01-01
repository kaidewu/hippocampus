use std::sync::Arc;
use std::time::Instant;

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::api::Scheme;
use crate::api::link::error_response;
use crate::domain::well_formed_session;
use crate::schemas::{LoginRequest, SessionInfo};
use crate::services::{
    AuthService, LibraryService, LinkError, RecallService, SESSION_TTL, SessionService,
};

const COOKIE_NAME: &str = "hippocampus_session";
// Browsers refuse a `__Host-` cookie that was not set over HTTPS.
const SECURE_COOKIE_NAME: &str = "__Host-hippocampus_session";

#[derive(Clone)]
pub struct WebState {
    pub scheme: Scheme,
    pub auth: Arc<AuthService>,
    pub sessions: Arc<SessionService>,
    pub recall: Arc<RecallService>,
    pub library: Arc<LibraryService>,
}

impl WebState {
    pub fn session<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        match self.scheme {
            Scheme::Http => session_cookie(headers),
            Scheme::Https => cookie(headers, SECURE_COOKIE_NAME),
        }
    }

    pub fn remaining_secs(&self, headers: &HeaderMap) -> Option<u64> {
        let token = self.session(headers)?;
        let left = self.sessions.remaining(token, Instant::now())?;
        Some(left.as_secs())
    }
}

pub fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    cookie(headers, COOKIE_NAME)
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(k, v)| (k == name && well_formed_session(v)).then_some(v))
}

fn set_cookie(scheme: Scheme, value: &str, max_age: u64) -> HeaderValue {
    let (name, secure) = match scheme {
        Scheme::Http => (COOKIE_NAME, ""),
        Scheme::Https => (SECURE_COOKIE_NAME, "; Secure"),
    };
    let cookie =
        format!("{name}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}");
    HeaderValue::from_str(&cookie).unwrap_or_else(|_| HeaderValue::from_static(""))
}

pub fn unauthorized() -> Response {
    tracing::warn!(reason = "session", "request rejected");
    error_response(StatusCode::UNAUTHORIZED, "unauthorized", None)
}

pub async fn same_origin(State(scheme): State<Scheme>, req: Request, next: Next) -> Response {
    let unsafe_method = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if unsafe_method {
        let host = req.headers().get(header::HOST).map(HeaderValue::as_bytes);
        let origin = req.headers().get(header::ORIGIN).map(HeaderValue::as_bytes);
        let matches = match (host, origin) {
            (Some(host), Some(origin)) => {
                origin
                    == [scheme.origin_prefix().as_bytes(), host]
                        .concat()
                        .as_slice()
            }
            _ => false,
        };
        if !matches {
            tracing::warn!(reason = "origin", "request rejected");
            return error_response(StatusCode::FORBIDDEN, "forbidden", None);
        }
    }
    next.run(req).await
}

pub async fn login(
    State(state): State<WebState>,
    request: Result<Json<LoginRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match request {
        Ok(json) => json,
        Err(rejection) => {
            let status = if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::BAD_REQUEST
            };
            return error_response(status, "invalid", None);
        }
    };
    match state.auth.verify_admin(&request.password).await {
        Ok(()) => match state.sessions.create(Instant::now()) {
            Ok(token) => {
                let ttl = SESSION_TTL.as_secs();
                let mut response = Json(SessionInfo {
                    expires_in_secs: ttl,
                })
                .into_response();
                response.headers_mut().insert(
                    header::SET_COOKIE,
                    set_cookie(state.scheme, token.expose(), ttl),
                );
                response
            }
            Err(_) => error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal", None),
        },
        Err(LinkError::Invalid) => error_response(StatusCode::BAD_REQUEST, "invalid", None),
        Err(LinkError::Unauthorized) => {
            tracing::warn!(reason = "password", "request rejected");
            error_response(StatusCode::UNAUTHORIZED, "unauthorized", None)
        }
        Err(LinkError::Locked { retry_after }) => {
            tracing::warn!(reason = "locked", "request rejected");
            let secs = retry_after.as_secs().max(1);
            error_response(StatusCode::TOO_MANY_REQUESTS, "locked", Some(secs))
        }
        Err(LinkError::Internal) => {
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "internal", None)
        }
    }
}

pub async fn current(State(state): State<WebState>, headers: HeaderMap) -> Response {
    match state.remaining_secs(&headers) {
        Some(expires_in_secs) => Json(SessionInfo { expires_in_secs }).into_response(),
        None => unauthorized(),
    }
}

pub async fn logout(State(state): State<WebState>, headers: HeaderMap) -> Response {
    if let Some(token) = state.session(&headers) {
        state.sessions.revoke(token);
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::SET_COOKIE, set_cookie(state.scheme, "", 0));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(values: &[&str]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for v in values {
            map.append(header::COOKIE, HeaderValue::from_str(v).unwrap());
        }
        map
    }

    fn token(c: char) -> String {
        format!("hps_{}", c.to_string().repeat(64))
    }

    #[test]
    fn cookie_parse() {
        let t = token('a');
        let both = format!("theme=dark;  hippocampus_session={t} ; x=1");
        assert_eq!(session_cookie(&headers(&[&both])), Some(t.as_str()));
        let second = format!("hippocampus_session={t}");
        assert_eq!(
            session_cookie(&headers(&["a=b", &second])),
            Some(t.as_str())
        );
        let prefixed = format!("xhippocampus_session={t}");
        assert_eq!(session_cookie(&headers(&[&prefixed])), None);
        assert_eq!(
            session_cookie(&headers(&["hippocampus_session=garbage"])),
            None
        );
        assert_eq!(session_cookie(&HeaderMap::new()), None);
    }
}
