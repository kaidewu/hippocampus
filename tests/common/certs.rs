use hippocampus::domain::AuthorityCert;
use hippocampus::services::ServerIdentity;
use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, Issuer, KeyPair,
};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
use time::{Duration, OffsetDateTime};

pub const LOOPBACK_NAMES: [&str; 3] = ["127.0.0.1", "::1", "localhost"];

pub struct TestAuthority {
    issuer: Issuer<'static, KeyPair>,
    pub cert: AuthorityCert,
    pub key_pem: String,
}

impl TestAuthority {
    pub fn new(name: &str) -> Self {
        let key = KeyPair::generate().unwrap();
        let mut params = params(name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let cert = params.self_signed(&key).unwrap();
        Self {
            cert: AuthorityCert::from_der(cert.der()).unwrap(),
            key_pem: key.serialize_pem(),
            issuer: Issuer::new(params, key),
        }
    }

    pub fn intermediate(&self, name: &str) -> Self {
        let key = KeyPair::generate().unwrap();
        let mut params = params(name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let cert = params.signed_by(&key, &self.issuer).unwrap();
        Self {
            cert: AuthorityCert::from_der(cert.der()).unwrap(),
            key_pem: key.serialize_pem(),
            issuer: Issuer::new(params, key),
        }
    }

    pub fn server(&self, names: &[&str]) -> ServerIdentity {
        let now = OffsetDateTime::now_utc();
        self.server_valid(names, now - Duration::days(1), now + Duration::days(30))
    }

    pub fn expired_server(&self, names: &[&str]) -> ServerIdentity {
        let now = OffsetDateTime::now_utc();
        self.server_valid(names, now - Duration::days(30), now - Duration::days(1))
    }

    pub fn server_valid(
        &self,
        names: &[&str],
        not_before: OffsetDateTime,
        not_after: OffsetDateTime,
    ) -> ServerIdentity {
        let key = KeyPair::generate().unwrap();
        let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
        let mut params = CertificateParams::new(names).unwrap();
        params.not_before = not_before;
        params.not_after = not_after;
        let cert = params.signed_by(&key, &self.issuer).unwrap();
        ServerIdentity {
            chain: vec![cert.der().clone()],
            key: PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der())),
        }
    }
}

/// The chain and the key of `identity` as an owner would keep them.
pub fn identity_pem(identity: &ServerIdentity) -> (String, String) {
    let chain = identity
        .chain
        .iter()
        .map(|der| pem::encode(&pem::Pem::new("CERTIFICATE", der.to_vec())))
        .collect();
    let key = pem::Pem::new("PRIVATE KEY", identity.key.secret_der().to_vec());
    (chain, pem::encode(&key))
}

/// A self-signed certificate for `names`, marked as an authority or not; no name when empty.
pub fn self_signed_pem(names: &[&str], ca: bool) -> (String, String) {
    let key = KeyPair::generate().unwrap();
    let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
    let mut params = CertificateParams::new(names).unwrap();
    if ca {
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    }
    let cert = params.self_signed(&key).unwrap();
    (cert.pem(), key.serialize_pem())
}

/// An authority whose own validity ended yesterday.
pub fn expired_authority_pem() -> String {
    let key = KeyPair::generate().unwrap();
    let mut params = params("expired");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.not_before = OffsetDateTime::now_utc() - Duration::days(30);
    params.not_after = OffsetDateTime::now_utc() - Duration::days(1);
    params.self_signed(&key).unwrap().pem()
}

fn params(name: &str) -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, name);
    params
}
