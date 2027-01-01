use std::fmt;

use pem::{EncodeConfig, LineEnding, Pem};
use rustls::RootCertStore;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;

use super::Fingerprint;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AuthorityCertError {
    #[error("expected exactly one certificate")]
    NotOne,
    #[error("the certificate cannot be read")]
    Malformed,
    #[error("the certificate is not a certificate authority")]
    NotCa,
}

#[derive(Clone, PartialEq, Eq)]
pub struct AuthorityCert {
    der: CertificateDer<'static>,
}

impl fmt::Debug for AuthorityCert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AuthorityCert({})", self.fingerprint())
    }
}

impl AuthorityCert {
    pub fn from_der(der: &[u8]) -> Result<Self, AuthorityCertError> {
        let (rest, cert) =
            x509_parser::parse_x509_certificate(der).map_err(|_| AuthorityCertError::Malformed)?;
        if !rest.is_empty() {
            return Err(AuthorityCertError::NotOne);
        }
        if !cert.is_ca() {
            return Err(AuthorityCertError::NotCa);
        }
        let der = CertificateDer::from(der.to_vec());
        RootCertStore::empty()
            .add(der.clone())
            .map_err(|_| AuthorityCertError::Malformed)?;
        Ok(Self { der })
    }

    /// Sections other than certificates, such as a key, are dropped.
    pub fn from_pem(pem: &[u8]) -> Result<Self, AuthorityCertError> {
        let mut certificates = CertificateDer::pem_slice_iter(pem);
        let first = certificates
            .next()
            .ok_or(AuthorityCertError::NotOne)?
            .map_err(|_| AuthorityCertError::Malformed)?;
        if certificates.next().is_some() {
            return Err(AuthorityCertError::NotOne);
        }
        Self::from_der(&first)
    }

    pub fn der(&self) -> &CertificateDer<'static> {
        &self.der
    }

    pub fn to_pem(&self) -> String {
        pem::encode_config(
            &Pem::new("CERTIFICATE", self.der.to_vec()),
            EncodeConfig::new().set_line_ending(LineEnding::LF),
        )
    }

    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of(&self.der)
    }
}

#[cfg(test)]
mod tests {
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair};

    use super::*;

    fn certificate(ca: bool) -> (Vec<u8>, String, String) {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::default();
        if ca {
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        }
        let cert = params.self_signed(&key).unwrap();
        (cert.der().to_vec(), cert.pem(), key.serialize_pem())
    }

    #[test]
    fn pem_and_der_round_trip() {
        let (der, pem, _) = certificate(true);
        let cert = AuthorityCert::from_der(&der).unwrap();
        assert_eq!(AuthorityCert::from_pem(pem.as_bytes()), Ok(cert.clone()));
        let written = cert.to_pem();
        assert!(!written.contains('\r'));
        assert_eq!(written.matches("BEGIN CERTIFICATE").count(), 1);
        assert_eq!(
            AuthorityCert::from_pem(written.as_bytes()),
            Ok(cert.clone())
        );
        assert_eq!(cert.der().as_ref(), der);
        assert_eq!(cert.fingerprint(), Fingerprint::of(&der));
        assert!(format!("{cert:?}").contains(&cert.fingerprint().to_string()));
    }

    #[test]
    fn a_key_in_the_pem_is_dropped() {
        let (der, pem, key) = certificate(true);
        let cert = AuthorityCert::from_pem(format!("{key}{pem}").as_bytes()).unwrap();
        assert_eq!(cert.der().as_ref(), der);
        assert!(!cert.to_pem().contains("PRIVATE"));
    }

    #[test]
    fn refuses_anything_but_one_authority() {
        use AuthorityCertError::{Malformed, NotCa, NotOne};
        let (der, pem, key) = certificate(true);
        let (leaf, leaf_pem, _) = certificate(false);
        let pem_err = |text: &str| AuthorityCert::from_pem(text.as_bytes()).unwrap_err();
        let der_err = |bytes: &[u8]| AuthorityCert::from_der(bytes).unwrap_err();
        assert_eq!(pem_err(&format!("{pem}{pem}")), NotOne);
        assert_eq!(pem_err("not a certificate"), NotOne);
        assert_eq!(pem_err(""), NotOne);
        assert_eq!(pem_err(&key), NotOne);
        assert_eq!(pem_err(&leaf_pem), NotCa);
        assert_eq!(
            pem_err("-----BEGIN CERTIFICATE-----\n!!\n-----END CERTIFICATE-----\n"),
            Malformed
        );
        assert_eq!(der_err(&leaf), NotCa);
        assert_eq!(der_err(&[der.clone(), der.clone()].concat()), NotOne);
        assert_eq!(der_err(&[der.clone(), vec![0]].concat()), NotOne);
        assert_eq!(der_err(b"text"), Malformed);
    }
}
