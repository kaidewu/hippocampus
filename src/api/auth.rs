use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};

use crate::recall::model::hex;

pub const TOKEN_PREFIX: &str = "hpl_";
const TOKEN_BYTES: usize = 32;

pub fn generate_token() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes)?;
    Ok(format!("{TOKEN_PREFIX}{}", hex(&bytes)))
}

pub fn well_formed(token: &str) -> bool {
    token.strip_prefix(TOKEN_PREFIX).is_some_and(|rest| {
        rest.len() == TOKEN_BYTES * 2
            && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

#[derive(Clone)]
pub struct TokenDigest([u8; 32]);

impl TokenDigest {
    pub fn of(token: &str) -> Self {
        Self(Sha256::digest(token.as_bytes()).into())
    }

    pub fn matches(&self, presented: &str) -> bool {
        let other = Self::of(presented);
        self.0
            .iter()
            .zip(other.0)
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
    }
}

#[derive(Clone)]
pub struct Access {
    pub port: u16,
    pub bind: IpAddr,
    pub token: Option<TokenDigest>,
}

impl Access {
    pub fn loopback(port: u16) -> Self {
        Self {
            port,
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            token: None,
        }
    }

    pub fn host_ip_allowed(&self, ip: IpAddr) -> bool {
        self.bind.is_unspecified() || (!self.bind.is_loopback() && ip == self.bind)
    }
}

const UNAUTHORIZED: &str =
    "unauthorized: missing or wrong bearer token (hippocampus init prints the Claude Code config)";

pub async fn bearer(State(access): State<Arc<Access>>, req: Request, next: Next) -> Response {
    let Some(expected) = &access.token else {
        return next.run(req).await;
    };
    let allowed = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|presented| expected.matches(presented));
    if allowed {
        return next.run(req).await;
    }
    tracing::warn!(reason = "token", "request rejected");
    (
        StatusCode::UNAUTHORIZED,
        [
            (header::WWW_AUTHENTICATE, "Bearer"),
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
        ],
        UNAUTHORIZED,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_token_is_well_formed_and_unique() {
        let a = generate_token().unwrap();
        assert_eq!(a.len(), 68);
        assert!(a.starts_with("hpl_"));
        assert!(well_formed(&a));
        assert_ne!(a, generate_token().unwrap());
    }

    #[test]
    fn well_formed_rejects_bad_shapes() {
        let hex64 = "a".repeat(64);
        assert!(well_formed(&format!("hpl_{hex64}")));
        assert!(!well_formed(&format!("hpl_{}", "A".repeat(64))));
        assert!(!well_formed(&format!("hpl_{}", "a".repeat(63))));
        assert!(!well_formed(&format!("hpl_{}", "a".repeat(65))));
        assert!(!well_formed(&format!("hpx_{hex64}")));
        assert!(!well_formed(&hex64));
    }

    #[test]
    fn digest_matches_only_the_token() {
        let token = generate_token().unwrap();
        let digest = TokenDigest::of(&token);
        assert!(digest.matches(&token));
        let mut changed = token.clone();
        changed.pop();
        changed.push(if token.ends_with('0') { '1' } else { '0' });
        assert!(!digest.matches(&changed));
        assert!(!digest.matches(""));
        assert!(!digest.matches(&format!("{token} ")));
    }

    #[test]
    fn host_ip_rule_follows_bind() {
        let specific = |ip: &str| Access {
            bind: ip.parse().unwrap(),
            ..Access::loopback(1)
        };
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        let bound = specific("192.0.2.10");
        assert!(bound.host_ip_allowed(ip("192.0.2.10")));
        assert!(!bound.host_ip_allowed(ip("198.51.100.1")));
        assert!(specific("0.0.0.0").host_ip_allowed(ip("198.51.100.1")));
        assert!(specific("::").host_ip_allowed(ip("2001:db8::1")));
        assert!(!Access::loopback(1).host_ip_allowed(ip("192.0.2.10")));
        assert!(!Access::loopback(1).host_ip_allowed(ip("127.0.0.2")));
    }
}
