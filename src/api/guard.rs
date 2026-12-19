use std::net::IpAddr;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header, uri::Authority};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use super::auth::Access;

const LOOPBACK_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "::1"];

fn host_allowed(value: Option<&HeaderValue>, access: &Access) -> bool {
    let Some(authority) = value
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<Authority>().ok())
    else {
        return false;
    };
    if authority.port_u16() != Some(access.port) {
        return false;
    }
    let host = authority
        .host()
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    LOOPBACK_HOSTS.contains(&host.as_str())
        || host
            .parse::<IpAddr>()
            .is_ok_and(|ip| access.host_ip_allowed(ip))
}

fn origin_allowed(
    origin: Option<&HeaderValue>,
    host: Option<&HeaderValue>,
    access: &Access,
) -> bool {
    let Some(origin) = origin else {
        return true;
    };
    let Ok(origin) = origin.to_str() else {
        return false;
    };
    let port = access.port;
    let loopback = [
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
        format!("http://[::1]:{port}"),
    ];
    loopback.iter().any(|allowed| allowed == origin)
        || (!access.bind.is_loopback()
            && host
                .and_then(|h| h.to_str().ok())
                .is_some_and(|h| origin == format!("http://{h}")))
}

fn reject(reason: &'static str) -> Response {
    tracing::warn!(reason, "request rejected");
    (
        StatusCode::FORBIDDEN,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("forbidden: {reason} not allowed"),
    )
        .into_response()
}

pub async fn host_origin(State(access): State<Arc<Access>>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    let host = headers.get(header::HOST);
    if !host_allowed(host, &access) {
        return reject("host");
    }
    if !origin_allowed(headers.get(header::ORIGIN), host, &access) {
        return reject("origin");
    }
    next.run(req).await
}
