use std::time::Duration;

use ureq::tls::{Certificate, RootCerts, TlsConfig};

use crate::domain::AuthorityCert;
use crate::schemas::config::CloudLink;

/// The only builder of agents that talk to the cloud.
#[derive(Clone, Debug)]
pub struct CloudTrust {
    roots: RootCerts,
}

impl CloudTrust {
    pub fn public() -> Self {
        Self {
            roots: RootCerts::WebPki,
        }
    }

    pub fn only(authority: &AuthorityCert) -> Self {
        let root = Certificate::from_der(authority.der()).to_owned();
        Self {
            roots: RootCerts::new_with_certs(&[root]),
        }
    }

    pub fn of(link: &CloudLink) -> Self {
        link.authority
            .as_ref()
            .map_or_else(Self::public, Self::only)
    }

    pub fn agent(&self, connect: Option<Duration>, global: Duration) -> ureq::Agent {
        ureq::Agent::config_builder()
            .tls_config(TlsConfig::builder().root_certs(self.roots.clone()).build())
            .timeout_connect(connect)
            .timeout_global(Some(global))
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .build()
            .into()
    }
}

/// A failed handshake arrives as `Error::Io` with the `rustls` error inside.
pub fn certificate_error(error: &ureq::Error) -> Option<&rustls::CertificateError> {
    let cause = match error {
        ureq::Error::Rustls(cause) => cause,
        ureq::Error::Io(io) => io.get_ref()?.downcast_ref::<rustls::Error>()?,
        _ => return None,
    };
    match cause {
        rustls::Error::InvalidCertificate(certificate) => Some(certificate),
        _ => None,
    }
}
