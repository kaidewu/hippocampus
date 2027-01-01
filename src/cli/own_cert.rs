//! The owner's certificate: read and checked before anything listens.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use clap::Args;
use rustls::client::verify_server_cert_signed_by_trust_anchor;
use rustls::crypto::aws_lc_rs;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::sign::CertifiedKey;
use rustls::{InconsistentKeys, RootCertStore};
use time::OffsetDateTime;
use x509_parser::certificate::X509Certificate;
use x509_parser::extensions::GeneralName;

use crate::domain::AuthorityCert;
use crate::services::ServerIdentity;

#[derive(Debug, Default, Args)]
pub struct OwnCertArgs {
    /// Your own certificate chain in PEM, leaf first; needs --tls-key.
    #[arg(long, env = "HIPPOCAMPUS_TLS_CERT")]
    pub tls_cert: Option<String>,
    /// Unencrypted PEM key of --tls-cert.
    #[arg(long, env = "HIPPOCAMPUS_TLS_KEY")]
    pub tls_key: Option<String>,
    /// PEM certificate of the authority that signed --tls-cert, when it is not a public one.
    #[arg(long, env = "HIPPOCAMPUS_TLS_AUTHORITY")]
    pub tls_authority: Option<String>,
}

#[derive(Debug)]
pub struct OwnCertFiles {
    pub certificate: PathBuf,
    pub key: PathBuf,
    pub authority: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnSetting {
    Certificate,
    Key,
    Authority,
}

impl fmt::Display for OwnSetting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Certificate => "--tls-cert / HIPPOCAMPUS_TLS_CERT",
            Self::Key => "--tls-key / HIPPOCAMPUS_TLS_KEY",
            Self::Authority => "--tls-authority / HIPPOCAMPUS_TLS_AUTHORITY",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OwnCertProblem {
    #[error("no PEM certificate can be read")]
    NoCertificate,
    #[error("the certificate cannot be used")]
    BadCertificate,
    #[error("the server certificate is a certificate authority; it cannot serve TLS")]
    LeafIsAuthority,
    #[error("the certificate has expired; check the system clock too")]
    Expired,
    #[error("the certificate is not valid yet; check the system clock too")]
    NotYetValid,
    #[error("the certificate has no host name or address")]
    NoName,
    #[error("no unencrypted private key in a supported format")]
    NoKey,
    #[error("the key does not match the certificate")]
    KeyMismatch,
    #[error("expected exactly one certificate authority")]
    NotOneAuthority,
    #[error(
        "the certificate chain does not verify against this authority; put every intermediate in --tls-cert"
    )]
    Unverified,
}

#[derive(Debug, thiserror::Error)]
pub enum OwnCertError {
    #[error("{setting}: cannot read {}: {source}", path.display())]
    Read {
        setting: OwnSetting,
        path: PathBuf,
        source: io::Error,
    },
    #[error("{setting}: {}: {problem}", path.display())]
    Invalid {
        setting: OwnSetting,
        path: PathBuf,
        problem: OwnCertProblem,
    },
}

/// No `Debug`: it holds the key.
pub struct OwnCertificate {
    pub identity: ServerIdentity,
    pub authority: Option<AuthorityCert>,
}

impl OwnCertificate {
    pub fn open(files: &OwnCertFiles, now: OffsetDateTime) -> Result<Self, OwnCertError> {
        let certificate = Source::read(OwnSetting::Certificate, &files.certificate)?;
        let key = Source::read(OwnSetting::Key, &files.key)?;
        let authority = files
            .authority
            .as_deref()
            .map(|path| Source::read(OwnSetting::Authority, path))
            .transpose()?;

        let chain = certificate.chain()?;
        certificate.check_leaf(&chain[0], now)?;
        let key = key.key_for(&chain, &certificate)?;
        let authority = authority
            .map(|source| source.authority(&chain, now))
            .transpose()?;
        Ok(Self {
            identity: ServerIdentity { chain, key },
            authority,
        })
    }
}

struct Source<'a> {
    setting: OwnSetting,
    path: &'a Path,
    bytes: Vec<u8>,
}

impl<'a> Source<'a> {
    fn read(setting: OwnSetting, path: &'a Path) -> Result<Self, OwnCertError> {
        let bytes = fs::read(path).map_err(|source| OwnCertError::Read {
            setting,
            path: path.to_owned(),
            source,
        })?;
        Ok(Self {
            setting,
            path,
            bytes,
        })
    }

    fn invalid(&self, problem: OwnCertProblem) -> OwnCertError {
        OwnCertError::Invalid {
            setting: self.setting,
            path: self.path.to_owned(),
            problem,
        }
    }

    fn chain(&self) -> Result<Vec<CertificateDer<'static>>, OwnCertError> {
        let chain = CertificateDer::pem_slice_iter(&self.bytes)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| self.invalid(OwnCertProblem::NoCertificate))?;
        if chain.is_empty() {
            return Err(self.invalid(OwnCertProblem::NoCertificate));
        }
        Ok(chain)
    }

    fn parse<'d>(&self, der: &'d [u8]) -> Result<X509Certificate<'d>, OwnCertError> {
        match x509_parser::parse_x509_certificate(der) {
            Ok(([], cert)) => Ok(cert),
            _ => Err(self.invalid(OwnCertProblem::BadCertificate)),
        }
    }

    fn check_dates(
        &self,
        cert: &X509Certificate<'_>,
        now: OffsetDateTime,
    ) -> Result<(), OwnCertError> {
        if now < cert.validity().not_before.to_datetime() {
            Err(self.invalid(OwnCertProblem::NotYetValid))
        } else if now > cert.validity().not_after.to_datetime() {
            Err(self.invalid(OwnCertProblem::Expired))
        } else {
            Ok(())
        }
    }

    fn check_leaf(&self, der: &[u8], now: OffsetDateTime) -> Result<(), OwnCertError> {
        let leaf = self.parse(der)?;
        if leaf.is_ca() {
            return Err(self.invalid(OwnCertProblem::LeafIsAuthority));
        }
        self.check_dates(&leaf, now)?;
        let named =
            leaf.subject_alternative_name()
                .ok()
                .flatten()
                .is_some_and(|names| {
                    names.value.general_names.iter().any(|name| {
                        matches!(name, GeneralName::DNSName(_) | GeneralName::IPAddress(_))
                    })
                });
        if !named {
            return Err(self.invalid(OwnCertProblem::NoName));
        }
        Ok(())
    }

    fn key_for(
        &self,
        chain: &[CertificateDer<'static>],
        certificate: &Source<'_>,
    ) -> Result<PrivateKeyDer<'static>, OwnCertError> {
        let key = PrivateKeyDer::from_pem_slice(&self.bytes)
            .map_err(|_| self.invalid(OwnCertProblem::NoKey))?;
        match CertifiedKey::from_der(
            chain.to_vec(),
            key.clone_key(),
            &aws_lc_rs::default_provider(),
        ) {
            Ok(_) => Ok(key),
            Err(rustls::Error::InconsistentKeys(InconsistentKeys::KeyMismatch)) => {
                Err(self.invalid(OwnCertProblem::KeyMismatch))
            }
            Err(rustls::Error::InvalidCertificate(_)) => {
                Err(certificate.invalid(OwnCertProblem::BadCertificate))
            }
            Err(_) => Err(self.invalid(OwnCertProblem::NoKey)),
        }
    }

    /// The one authority, in date, that the chain verifies against.
    fn authority(
        &self,
        chain: &[CertificateDer<'static>],
        now: OffsetDateTime,
    ) -> Result<AuthorityCert, OwnCertError> {
        let authority = AuthorityCert::from_pem(&self.bytes)
            .map_err(|_| self.invalid(OwnCertProblem::NotOneAuthority))?;
        // rustls does not check the dates of a root.
        self.check_dates(&self.parse(authority.der())?, now)?;
        let unverified = |_| self.invalid(OwnCertProblem::Unverified);
        let mut roots = RootCertStore::empty();
        roots.add(authority.der().clone()).map_err(unverified)?;
        let leaf = ParsedCertificate::try_from(&chain[0]).map_err(unverified)?;
        let at = UnixTime::since_unix_epoch(std::time::Duration::from_secs(
            now.unix_timestamp().max(0).unsigned_abs(),
        ));
        verify_server_cert_signed_by_trust_anchor(
            &leaf,
            &roots,
            &chain[1..],
            at,
            aws_lc_rs::default_provider()
                .signature_verification_algorithms
                .all,
        )
        .map_err(unverified)?;
        Ok(authority)
    }
}
