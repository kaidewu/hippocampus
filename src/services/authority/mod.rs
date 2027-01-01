mod chain;
mod files;

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use time::{Duration, OffsetDateTime};

pub use self::chain::ServerIdentity;
use self::chain::{ChainError, Intermediate, Server, Validity};
use self::files::{INTERMEDIATE, ROOT, SERVER, TlsDir};
use crate::domain::{AuthorityCert, Fingerprint, TlsHost};

/// 2026-12-31T00:00:00Z. An earlier clock is one that was never set.
const CLOCK_SET_AFTER: i64 = 1_798_675_200;
const RENEW_WITHIN: Duration = Duration::days(30);

#[derive(Debug, thiserror::Error)]
pub enum AuthorityError {
    #[error("cannot access {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error(
        "{} is missing; restore it, or remove the tls directory to create a new authority",
        .0.display()
    )]
    Missing(PathBuf),
    #[error(
        "{} is damaged; restore it, or remove the tls directory to create a new authority",
        .0.display()
    )]
    Damaged(PathBuf),
    #[error(
        "{} does not match the rest of the chain; restore it, or remove the tls directory to create a new authority",
        .0.display()
    )]
    Mismatch(PathBuf),
    #[error("the authority has expired; remove the tls directory to create a new one")]
    Expired,
    #[error("the system clock is earlier than the start of the authority")]
    ClockBeforeAuthority,
    #[error("the system clock is not set; set it before creating the authority")]
    ClockUnset,
    #[error("cannot issue a certificate")]
    Issue,
}

pub struct CertificateAuthority {
    dir: TlsDir,
    hosts: BTreeSet<TlsHost>,
    root: AuthorityCert,
    root_validity: Validity,
    intermediate: Intermediate,
    server: Server,
    created: bool,
}

impl CertificateAuthority {
    /// Creates the chain on the first start; afterwards loads and validates it.
    pub fn open(
        data_dir: &Path,
        hosts: &BTreeSet<TlsHost>,
        now: OffsetDateTime,
    ) -> Result<Self, AuthorityError> {
        let dir = TlsDir::new(data_dir);
        dir.remove_staging()?;
        let created = !dir.exists()?;
        if created {
            create(&dir, hosts, now)?;
        }
        dir.repair()?;

        let root = chain::load_root(&dir.read(ROOT)?).map_err(at(&dir, ROOT))?;
        let intermediate = chain::load_intermediate(&dir.read(INTERMEDIATE)?, &root)
            .map_err(at(&dir, INTERMEDIATE))?;
        let server =
            chain::load_server(&dir.read(SERVER)?, &intermediate).map_err(at(&dir, SERVER))?;
        let mut authority = Self {
            root: AuthorityCert::from_der(&root.der)
                .map_err(|_| AuthorityError::Damaged(dir.path(ROOT)))?,
            root_validity: root.validity,
            hosts: hosts.clone(),
            dir,
            intermediate,
            server,
            created,
        };
        authority.check_clock(now)?;
        if authority.server.hosts != authority.hosts || !authority.server.validity.contains(now) {
            authority.reissue(now)?;
        }
        Ok(authority)
    }

    /// Replaces the server certificate when it is due. `true` means the identity changed.
    /// On failure the current identity stays.
    pub fn check(&mut self, now: OffsetDateTime) -> Result<bool, AuthorityError> {
        self.check_clock(now)?;
        let server = self.server.validity;
        let expiring = server.not_after - now < RENEW_WITHIN
            && server.not_after < self.intermediate.validity.not_after;
        let due = expiring || !server.contains(now);
        if due {
            self.reissue(now)?;
        }
        Ok(due)
    }

    pub fn identity(&self) -> &ServerIdentity {
        &self.server.identity
    }

    pub fn root(&self) -> &AuthorityCert {
        &self.root
    }

    pub fn fingerprint(&self) -> Fingerprint {
        self.root.fingerprint()
    }

    pub fn created(&self) -> bool {
        self.created
    }

    fn check_clock(&self, now: OffsetDateTime) -> Result<(), AuthorityError> {
        if now < self.root_validity.not_before {
            Err(AuthorityError::ClockBeforeAuthority)
        } else if now > self.root_validity.not_after || now > self.intermediate.validity.not_after {
            Err(AuthorityError::Expired)
        } else {
            Ok(())
        }
    }

    fn reissue(&mut self, now: OffsetDateTime) -> Result<(), AuthorityError> {
        let failed = at(&self.dir, SERVER);
        let pem = chain::issue_server(&self.intermediate, &self.hosts, now).map_err(failed)?;
        let server = chain::load_server(pem.as_bytes(), &self.intermediate)
            .map_err(at(&self.dir, SERVER))?;
        self.dir.replace(SERVER, &pem)?;
        self.server = server;
        Ok(())
    }
}

fn create(
    dir: &TlsDir,
    hosts: &BTreeSet<TlsHost>,
    now: OffsetDateTime,
) -> Result<(), AuthorityError> {
    if now.unix_timestamp() < CLOCK_SET_AFTER {
        return Err(AuthorityError::ClockUnset);
    }
    let chain = chain::create(hosts, now).map_err(|_| AuthorityError::Issue)?;
    dir.create(&[
        (ROOT, &chain.root_pem),
        (INTERMEDIATE, &chain.intermediate_pem),
        (SERVER, &chain.server_pem),
    ])
}

fn at(dir: &TlsDir, name: &str) -> impl FnOnce(ChainError) -> AuthorityError {
    let path = dir.path(name);
    |error| match error {
        ChainError::Damaged => AuthorityError::Damaged(path),
        ChainError::Mismatch => AuthorityError::Mismatch(path),
        ChainError::Issue => AuthorityError::Issue,
    }
}
