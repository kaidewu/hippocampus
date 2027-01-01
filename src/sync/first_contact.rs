//! Deciding what to trust before a secret is sent. Nothing here sends one.

use std::io;
use std::time::Duration;

use rustls::CertificateError;
use ureq::http::{Response, StatusCode};
use ureq::tls::TlsConfig;
use ureq::{Body, Error};

use crate::domain::{AuthorityCert, CloudUrl, Fingerprint};
use crate::sync::trust::{CloudTrust, certificate_error};

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_AUTHORITY_BYTES: u64 = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum TrustError {
    #[error("cannot reach the cloud")]
    Unreachable,
    #[error("--fingerprint needs an https:// address")]
    FingerprintWithoutTls,
    #[error(
        "the cloud has its own certificate authority and nobody can confirm it here; pass --fingerprint with the value in the cloud's log"
    )]
    FingerprintNeeded,
    #[error("the cloud's authority does not match the fingerprint")]
    FingerprintMismatch,
    #[error("the cloud offers no certificate authority")]
    NoAuthority,
    #[error("the cloud did not send exactly one authority certificate")]
    BadAuthority,
    #[error("the cloud's certificate has expired; check it and the clock of this device")]
    Expired,
    #[error("the cloud's certificate is not valid yet; check the clock of this device")]
    NotYetValid,
    #[error("the cloud's certificate is for another address")]
    WrongHost,
    #[error("the cloud's certificate was not issued by the authority it offers")]
    ForeignAuthority,
    #[error("the cloud's certificate is not accepted")]
    Rejected,
    #[error("link aborted; nothing changed")]
    Declined,
    #[error("cannot read the answer")]
    Ask(#[source] io::Error),
}

impl From<&Error> for TrustError {
    fn from(error: &Error) -> Self {
        use CertificateError as C;
        match certificate_error(error) {
            None => Self::Unreachable,
            Some(C::Expired | C::ExpiredContext { .. }) => Self::Expired,
            Some(C::NotValidYet | C::NotValidYetContext { .. }) => Self::NotYetValid,
            Some(C::NotValidForName | C::NotValidForNameContext { .. }) => Self::WrongHost,
            Some(_) => Self::Rejected,
        }
    }
}

pub type Confirm<'a> = &'a mut dyn FnMut(&CloudUrl, Fingerprint) -> io::Result<bool>;

pub struct TrustSteps<'a> {
    pub public: CloudTrust,
    /// `None`: unattended.
    pub confirm: Option<Confirm<'a>>,
}

impl TrustSteps<'_> {
    pub fn unattended() -> Self {
        Self {
            public: CloudTrust::public(),
            confirm: None,
        }
    }

    /// The authority to store and accept from now on; `None` leaves the public roots.
    pub fn establish(
        self,
        url: &CloudUrl,
        expected: Option<Fingerprint>,
    ) -> Result<Option<AuthorityCert>, TrustError> {
        if !url.is_https() {
            return match expected {
                Some(_) => Err(TrustError::FingerprintWithoutTls),
                None => Ok(None),
            };
        }
        let cert = match get(&self.public.agent(None, TIMEOUT), url) {
            Ok(response) => {
                let Some(expected) = expected else {
                    return Ok(None);
                };
                let cert = read_authority(response)?;
                matching(&cert, expected)?;
                cert
            }
            Err(e) if matches!(certificate_error(&e), Some(CertificateError::UnknownIssuer)) => {
                self.first_contact(url, expected)?
            }
            Err(e) => return Err(TrustError::from(&e)),
        };
        verify(url, &cert)?;
        Ok(Some(cert))
    }

    fn first_contact(
        self,
        url: &CloudUrl,
        expected: Option<Fingerprint>,
    ) -> Result<AuthorityCert, TrustError> {
        match (expected, self.confirm) {
            (Some(expected), _) => {
                let cert = download_unverified(url)?;
                matching(&cert, expected)?;
                Ok(cert)
            }
            (None, Some(confirm)) => {
                let cert = download_unverified(url)?;
                if confirm(url, cert.fingerprint()).map_err(TrustError::Ask)? {
                    Ok(cert)
                } else {
                    Err(TrustError::Declined)
                }
            }
            (None, None) => Err(TrustError::FingerprintNeeded),
        }
    }
}

/// The only request made without verification: it takes an address and returns a certificate.
fn download_unverified(url: &CloudUrl) -> Result<AuthorityCert, TrustError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().disable_verification(true).build())
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .max_redirects(0)
        .proxy(None)
        .build()
        .into();
    read_authority(get(&agent, url).map_err(|e| TrustError::from(&e))?)
}

fn get(agent: &ureq::Agent, url: &CloudUrl) -> Result<Response<Body>, Error> {
    agent.get(format!("{url}/v1/authority")).call()
}

fn read_authority(mut response: Response<Body>) -> Result<AuthorityCert, TrustError> {
    match response.status() {
        StatusCode::OK => {}
        StatusCode::NOT_FOUND => return Err(TrustError::NoAuthority),
        _ => return Err(TrustError::BadAuthority),
    }
    let der = response
        .body_mut()
        .with_config()
        .limit(MAX_AUTHORITY_BYTES)
        .read_to_vec()
        .map_err(|e| match e {
            Error::BodyExceedsLimit(_) => TrustError::BadAuthority,
            _ => TrustError::Unreachable,
        })?;
    AuthorityCert::from_der(&der).map_err(|_| TrustError::BadAuthority)
}

fn matching(cert: &AuthorityCert, expected: Fingerprint) -> Result<(), TrustError> {
    if cert.fingerprint() == expected {
        Ok(())
    } else {
        Err(TrustError::FingerprintMismatch)
    }
}

/// A relayed authority does not make the relay the cloud: its own certificate must chain to it.
fn verify(url: &CloudUrl, authority: &AuthorityCert) -> Result<(), TrustError> {
    match get(&CloudTrust::only(authority).agent(None, TIMEOUT), url) {
        Ok(_) => Ok(()),
        Err(e) => Err(match certificate_error(&e) {
            Some(CertificateError::UnknownIssuer | CertificateError::BadSignature) => {
                TrustError::ForeignAuthority
            }
            _ => TrustError::from(&e),
        }),
    }
}
