use std::collections::BTreeSet;
use std::net::IpAddr;

use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose,
    NameConstraints, PublicKeyData, SanType,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use time::{Duration, OffsetDateTime};
use x509_parser::certificate::X509Certificate;
use x509_parser::extensions::GeneralName;

use crate::domain::{PRIVATE_NETS, PRIVATE_SUFFIXES, TlsHost};

const CA_DAYS: i64 = 3650;
const SERVER_DAYS: i64 = 397;
const BACKDATE: Duration = Duration::days(1);

pub struct ServerIdentity {
    pub chain: Vec<CertificateDer<'static>>,
    pub key: PrivateKeyDer<'static>,
}

pub(super) enum ChainError {
    Damaged,
    Mismatch,
    Issue,
}

#[derive(Clone, Copy)]
pub(super) struct Validity {
    pub not_before: OffsetDateTime,
    pub not_after: OffsetDateTime,
}

impl Validity {
    pub fn contains(self, now: OffsetDateTime) -> bool {
        now >= self.not_before && now <= self.not_after
    }
}

pub(super) struct NewChain {
    pub root_pem: String,
    pub intermediate_pem: String,
    pub server_pem: String,
}

pub(super) struct Root {
    pub der: CertificateDer<'static>,
    pub validity: Validity,
}

pub(super) struct Intermediate {
    der: CertificateDer<'static>,
    issuer: Issuer<'static, KeyPair>,
    pub validity: Validity,
}

pub(super) struct Server {
    pub identity: ServerIdentity,
    pub hosts: BTreeSet<TlsHost>,
    pub validity: Validity,
}

/// The root key never leaves this function.
pub(super) fn create(
    hosts: &BTreeSet<TlsHost>,
    now: OffsetDateTime,
) -> Result<NewChain, ChainError> {
    let root_key = generate_key()?;
    let root_params = ca_params("Hippocampus root", 1, now);
    let root = root_params.self_signed(&root_key).map_err(issue)?;
    let root_issuer = Issuer::new(root_params, root_key);

    let key = generate_key()?;
    let mut params = ca_params("Hippocampus intermediate", 0, now);
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.name_constraints = Some(private_only());
    params.use_authority_key_identifier_extension = true;
    let cert = params.signed_by(&key, &root_issuer).map_err(issue)?;
    let intermediate_pem = format!("{}{}", cert.pem(), key.serialize_pem());

    let root_pem = root.pem();
    let intermediate = load_intermediate(
        intermediate_pem.as_bytes(),
        &load_root(root_pem.as_bytes())?,
    )?;
    Ok(NewChain {
        server_pem: issue_server(&intermediate, hosts, now)?,
        root_pem,
        intermediate_pem,
    })
}

/// A PEM bundle with the new certificate and its key.
pub(super) fn issue_server(
    intermediate: &Intermediate,
    hosts: &BTreeSet<TlsHost>,
    now: OffsetDateTime,
) -> Result<String, ChainError> {
    let key = generate_key()?;
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params
        .distinguished_name
        .push(DnType::CommonName, "Hippocampus cloud");
    params.subject_alt_names = hosts
        .iter()
        .map(|host| match host {
            TlsHost::Ip(ip) => Ok(SanType::IpAddress(*ip)),
            TlsHost::Name(name) => name
                .as_str()
                .try_into()
                .map(SanType::DnsName)
                .map_err(issue),
        })
        .collect::<Result<_, _>>()?;
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.use_authority_key_identifier_extension = true;
    params.not_before = now - BACKDATE;
    params.not_after =
        (params.not_before + Duration::days(SERVER_DAYS)).min(intermediate.validity.not_after);
    let cert = params
        .signed_by(&key, &intermediate.issuer)
        .map_err(issue)?;
    Ok(format!("{}{}", cert.pem(), key.serialize_pem()))
}

pub(super) fn load_root(pem: &[u8]) -> Result<Root, ChainError> {
    let der = certificate(pem)?;
    let cert = parse(&der)?;
    cert.verify_signature(None)
        .map_err(|_| ChainError::Mismatch)?;
    let validity = validity(&cert);
    Ok(Root { der, validity })
}

pub(super) fn load_intermediate(pem: &[u8], root: &Root) -> Result<Intermediate, ChainError> {
    let der = certificate(pem)?;
    let cert = parse(&der)?;
    cert.verify_signature(Some(parse(&root.der)?.public_key()))
        .map_err(|_| ChainError::Mismatch)?;
    let (key, _) = key_of(pem, &cert)?;
    let validity = validity(&cert);
    let issuer = Issuer::from_ca_cert_der(&der, key).map_err(|_| ChainError::Damaged)?;
    Ok(Intermediate {
        der,
        issuer,
        validity,
    })
}

pub(super) fn load_server(pem: &[u8], intermediate: &Intermediate) -> Result<Server, ChainError> {
    let der = certificate(pem)?;
    let cert = parse(&der)?;
    cert.verify_signature(Some(parse(&intermediate.der)?.public_key()))
        .map_err(|_| ChainError::Mismatch)?;
    let (_, key) = key_of(pem, &cert)?;
    let hosts = hosts_of(&cert)?;
    let validity = validity(&cert);
    drop(cert);
    Ok(Server {
        identity: ServerIdentity {
            chain: vec![der, intermediate.der.clone()],
            key,
        },
        hosts,
        validity,
    })
}

fn generate_key() -> Result<KeyPair, ChainError> {
    KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(issue)
}

fn issue(_: rcgen::Error) -> ChainError {
    ChainError::Issue
}

fn ca_params(name: &str, path_len: u8, now: OffsetDateTime) -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, name);
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(path_len));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    params.not_before = now - BACKDATE;
    params.not_after = params.not_before + Duration::days(CA_DAYS);
    params
}

fn private_only() -> NameConstraints {
    let nets = PRIVATE_NETS.iter().map(|&(ip, len): &(IpAddr, u8)| {
        GeneralSubtree::IpAddress(CidrSubnet::from_addr_prefix(ip, len))
    });
    let names = PRIVATE_SUFFIXES
        .iter()
        .map(|suffix| GeneralSubtree::DnsName(suffix.to_string()));
    NameConstraints {
        permitted_subtrees: nets.chain(names).collect(),
        excluded_subtrees: Vec::new(),
    }
}

fn certificate(pem: &[u8]) -> Result<CertificateDer<'static>, ChainError> {
    CertificateDer::from_pem_slice(pem).map_err(|_| ChainError::Damaged)
}

fn parse<'a>(der: &'a CertificateDer<'_>) -> Result<X509Certificate<'a>, ChainError> {
    match x509_parser::parse_x509_certificate(der) {
        Ok(([], cert)) => Ok(cert),
        _ => Err(ChainError::Damaged),
    }
}

fn key_of(
    pem: &[u8],
    cert: &X509Certificate<'_>,
) -> Result<(KeyPair, PrivateKeyDer<'static>), ChainError> {
    let der = PrivateKeyDer::from_pem_slice(pem).map_err(|_| ChainError::Damaged)?;
    let key = KeyPair::try_from(&der).map_err(|_| ChainError::Damaged)?;
    if key.subject_public_key_info() != cert.public_key().raw {
        return Err(ChainError::Mismatch);
    }
    Ok((key, der))
}

fn validity(cert: &X509Certificate<'_>) -> Validity {
    Validity {
        not_before: cert.validity().not_before.to_datetime(),
        not_after: cert.validity().not_after.to_datetime(),
    }
}

fn hosts_of(cert: &X509Certificate<'_>) -> Result<BTreeSet<TlsHost>, ChainError> {
    let names = cert
        .subject_alternative_name()
        .ok()
        .flatten()
        .ok_or(ChainError::Damaged)?;
    names
        .value
        .general_names
        .iter()
        .map(|name| match name {
            GeneralName::DNSName(name) => Ok(TlsHost::Name(name.to_ascii_lowercase())),
            GeneralName::IPAddress(bytes) => <[u8; 4]>::try_from(*bytes)
                .map(IpAddr::from)
                .or_else(|_| <[u8; 16]>::try_from(*bytes).map(IpAddr::from))
                .map(TlsHost::Ip)
                .map_err(|_| ChainError::Damaged),
            _ => Err(ChainError::Damaged),
        })
        .collect()
}
