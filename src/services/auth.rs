use std::sync::Arc;
use std::time::{Duration, Instant};

use argon2::{Algorithm, Argon2, Params, PasswordHasher, PasswordVerifier, Version, password_hash};
use tokio::sync::Semaphore;
use uuid::Uuid;

use super::lockout::Lockout;
use super::memory::now_ms;
use crate::domain::{AdminPassword, DeviceToken, well_formed_device};
use crate::storage::sqlite::CLOUD_DEVICE_ID;
use crate::storage::{
    CloudAuthStore, NewToken, ReplaceOutcome, RevokeOutcome, StorageError, TokenReplacement,
    TokenRow,
};

const MAX_PASSWORD_BYTES: usize = 256;
const MAX_NAME_CHARS: usize = 64;
const MAX_DEVICE_ID_BYTES: usize = 64;
const HASHING_PERMITS: usize = 2;

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("token not found")]
    NotFound,
    #[error("token already revoked")]
    AlreadyRevoked,
    #[error("storage: {0}")]
    Storage(#[from] StorageError),
    #[error("credential generation or hashing failed")]
    Internal,
}

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("locked, retry in {retry_after:?}")]
    Locked { retry_after: Duration },
    #[error("unauthorized")]
    Unauthorized,
    #[error("invalid request")]
    Invalid,
    #[error("internal error")]
    Internal,
}

#[derive(Debug, thiserror::Error)]
pub enum RelinkError {
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error("unknown token")]
    UnknownToken,
}

#[derive(Debug)]
pub struct Relinked {
    pub old: Uuid,
    pub issued: Issued,
}

#[derive(Debug, thiserror::Error)]
pub enum PasswordChangeError {
    #[error("admin password is managed by a file")]
    Managed,
    #[error("new password rejected")]
    Invalid,
    #[error("request rejected")]
    BadRequest,
    #[error("current password is wrong")]
    WrongPassword,
    #[error("locked, retry in {retry_after:?}")]
    Locked { retry_after: Duration },
    #[error("internal error")]
    Internal,
}

#[derive(Debug)]
pub struct Issued {
    pub token_id: Uuid,
    pub token: DeviceToken,
}

pub struct AuthService {
    store: Arc<dyn CloudAuthStore>,
    lockout: Lockout,
    hashing: Arc<Semaphore>,
    dummy_phc: String,
    password_file: bool,
}

fn argon2() -> Result<Argon2<'static>, AuthError> {
    let params = Params::new(19456, 2, 1, None).map_err(|_| AuthError::Internal)?;
    Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
}

fn hash_core(core: &str) -> Result<String, AuthError> {
    argon2()?
        .hash_password(core.as_bytes())
        .map(|h| h.to_string())
        .map_err(|_| AuthError::Internal)
}

fn verify_core(core: &str, phc: &str) -> Result<bool, AuthError> {
    match argon2()?.verify_password(core.as_bytes(), phc) {
        Ok(()) => Ok(true),
        Err(password_hash::Error::PasswordInvalid) => Ok(false),
        Err(_) => Err(AuthError::Internal),
    }
}

fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME_CHARS).contains(&name.chars().count()) && !name.chars().any(char::is_control)
}

fn valid_device_id(id: &str) -> bool {
    (1..=MAX_DEVICE_ID_BYTES).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_graphic())
        && id != CLOUD_DEVICE_ID
}

impl AuthService {
    pub fn new(store: Arc<dyn CloudAuthStore>) -> Result<Self, AuthError> {
        let dummy = AdminPassword::generate().map_err(|_| AuthError::Internal)?;
        Ok(Self {
            store,
            lockout: Lockout::new(),
            hashing: Arc::new(Semaphore::new(HASHING_PERMITS)),
            dummy_phc: hash_core(dummy.core())?,
            password_file: false,
        })
    }

    pub fn with_password_file(mut self, managed: bool) -> Self {
        self.password_file = managed;
        self
    }

    pub fn password_managed(&self) -> bool {
        self.password_file
    }

    async fn blocking<T, F>(&self, f: F) -> Result<T, AuthError>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, AuthError> + Send + 'static,
    {
        let permit = Arc::clone(&self.hashing)
            .acquire_owned()
            .await
            .map_err(|_| AuthError::Internal)?;
        tokio::task::spawn_blocking(move || {
            let out = f();
            drop(permit);
            out
        })
        .await
        .map_err(|_| AuthError::Internal)?
    }

    async fn fresh_phc(&self) -> Result<(AdminPassword, String), AuthError> {
        let password = AdminPassword::generate().map_err(|_| AuthError::Internal)?;
        let core = password.core().to_owned();
        let phc = self.blocking(move || hash_core(&core)).await?;
        Ok((password, phc))
    }

    pub async fn ensure(&self) -> Result<Option<AdminPassword>, AuthError> {
        let (password, phc) = self.fresh_phc().await?;
        let inserted = self.store.insert_admin_if_absent(&phc, now_ms()).await?;
        Ok(inserted.then_some(password))
    }

    pub async fn adopt(&self, password: &AdminPassword) -> Result<bool, AuthError> {
        if let Some(phc) = self.store.admin_phc().await? {
            let core = password.core().to_owned();
            if self.blocking(move || verify_core(&core, &phc)).await? {
                return Ok(false);
            }
        }
        let core = password.core().to_owned();
        let phc = self.blocking(move || hash_core(&core)).await?;
        self.store.set_admin(&phc, now_ms()).await?;
        Ok(true)
    }

    pub async fn reset(&self) -> Result<AdminPassword, AuthError> {
        let (password, phc) = self.fresh_phc().await?;
        self.store.set_admin(&phc, now_ms()).await?;
        Ok(password)
    }

    /// The stored hash, if the password matches it.
    async fn check_password(&self, core: String) -> Result<Option<String>, AuthError> {
        let phc = self
            .store
            .admin_phc()
            .await?
            .unwrap_or_else(|| self.dummy_phc.clone());
        let missing = phc == self.dummy_phc;
        let (ok, phc) = self
            .blocking(move || Ok((verify_core(&core, &phc)?, phc)))
            .await?;
        Ok((ok && !missing).then_some(phc))
    }

    pub fn store(&self) -> Arc<dyn CloudAuthStore> {
        Arc::clone(&self.store)
    }

    pub async fn verify_admin(&self, password: &str) -> Result<(), LinkError> {
        self.verified_phc(password).await.map(drop)
    }

    async fn verified_phc(&self, password: &str) -> Result<String, LinkError> {
        if password.len() > MAX_PASSWORD_BYTES {
            return Err(LinkError::Invalid);
        }
        let core = AdminPassword::normalize(password);
        let mut verified = None;
        let outcome = self
            .lockout
            .run(Instant::now(), || {
                let slot = &mut verified;
                async move {
                    *slot = self.check_password(core).await?;
                    Ok::<_, AuthError>(slot.is_some())
                }
            })
            .await
            .map_err(|retry_after| LinkError::Locked { retry_after })?;
        outcome.map_err(|e| internal(&e))?;
        verified.ok_or(LinkError::Unauthorized)
    }

    pub async fn change_password(
        &self,
        current: &str,
        new: &str,
    ) -> Result<(), PasswordChangeError> {
        if self.password_file {
            return Err(PasswordChangeError::Managed);
        }
        let new = AdminPassword::parse(new).map_err(|_| PasswordChangeError::Invalid)?;
        self.verify_admin(current).await.map_err(|e| match e {
            LinkError::Unauthorized => PasswordChangeError::WrongPassword,
            LinkError::Locked { retry_after } => PasswordChangeError::Locked { retry_after },
            LinkError::Invalid => PasswordChangeError::BadRequest,
            LinkError::Internal => PasswordChangeError::Internal,
        })?;
        let core = new.core().to_owned();
        let phc = self
            .blocking(move || hash_core(&core))
            .await
            .map_err(|e| password_internal(&e))?;
        self.store
            .set_admin(&phc, now_ms())
            .await
            .map_err(|e| password_internal(&e))
    }

    pub async fn link(&self, password: &str, name: &str) -> Result<Issued, LinkError> {
        if !valid_name(name) {
            return Err(LinkError::Invalid);
        }
        self.verify_admin(password).await?;
        let token = DeviceToken::generate().map_err(|_| LinkError::Internal)?;
        let token_id = Uuid::now_v7();
        let row = NewToken {
            token_id,
            digest: token.digest(),
            name: name.to_owned(),
            created_at: now_ms(),
        };
        self.store
            .insert_token(&row)
            .await
            .map_err(|e| internal(&e))?;
        Ok(Issued { token_id, token })
    }

    pub async fn relink(
        &self,
        password: &str,
        token: &str,
        device_id: &str,
    ) -> Result<Relinked, RelinkError> {
        if !well_formed_device(token) || !valid_device_id(device_id) {
            return Err(LinkError::Invalid.into());
        }
        let verified_phc = self.verified_phc(password).await?;
        let new = DeviceToken::generate().map_err(|_| LinkError::Internal)?;
        let token_id = Uuid::now_v7();
        let replacement = TokenReplacement {
            presented: DeviceToken::digest_of(token),
            verified_phc,
            device_id: device_id.to_owned(),
            token_id,
            digest: new.digest(),
            now: now_ms(),
        };
        let outcome = self
            .store
            .replace_token(&replacement)
            .await
            .map_err(|e| internal(&e))?;
        match outcome {
            ReplaceOutcome::Replaced { old } => Ok(Relinked {
                old,
                issued: Issued {
                    token_id,
                    token: new,
                },
            }),
            ReplaceOutcome::UnknownToken => Err(RelinkError::UnknownToken),
            ReplaceOutcome::PasswordChanged => Err(LinkError::Unauthorized.into()),
        }
    }

    pub async fn list(&self) -> Result<Vec<TokenRow>, AuthError> {
        Ok(self.store.list_tokens().await?)
    }

    pub async fn revoke(&self, token_id: Uuid) -> Result<(), AuthError> {
        match self.store.revoke_token(token_id, now_ms()).await? {
            RevokeOutcome::Revoked => Ok(()),
            RevokeOutcome::AlreadyRevoked => Err(AuthError::AlreadyRevoked),
            RevokeOutcome::NotFound => Err(AuthError::NotFound),
        }
    }
}

fn internal(e: &dyn std::fmt::Display) -> LinkError {
    tracing::error!(error = %e, "link failure");
    LinkError::Internal
}

fn password_internal(e: &dyn std::fmt::Display) -> PasswordChangeError {
    tracing::error!(error = %e, "password change failure");
    PasswordChangeError::Internal
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::sqlite::{Role, SqliteStorage};

    const OLD: &str = "alder-harbor-bea-0001";
    const NEW: &str = "alder-harbor-bea-0002";

    async fn service(managed: bool) -> (tempfile::TempDir, AuthService) {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteStorage::open_with(&dir.path().join("h.db"), Role::Cloud)
            .await
            .unwrap();
        let svc = AuthService::new(Arc::new(store))
            .unwrap()
            .with_password_file(managed);
        svc.adopt(&AdminPassword::parse(OLD).unwrap())
            .await
            .unwrap();
        (dir, svc)
    }

    #[tokio::test]
    async fn change_swaps_password() {
        let (_dir, svc) = service(false).await;
        svc.change_password(OLD, NEW).await.unwrap();
        assert!(matches!(
            svc.verify_admin(OLD).await,
            Err(LinkError::Unauthorized)
        ));
        svc.verify_admin(NEW).await.unwrap();
    }

    #[tokio::test]
    async fn bad_new_password_skips_lockout() {
        let (_dir, svc) = service(false).await;
        for _ in 0..6 {
            let got = svc.change_password(OLD, "short").await;
            assert!(matches!(got, Err(PasswordChangeError::Invalid)));
        }
        svc.verify_admin(OLD).await.unwrap();
    }

    #[tokio::test]
    async fn wrong_current_locks_after_five() {
        let (_dir, svc) = service(false).await;
        for _ in 0..5 {
            let got = svc.change_password("wrong-current-password", NEW).await;
            assert!(matches!(got, Err(PasswordChangeError::WrongPassword)));
        }
        let got = svc.change_password(OLD, NEW).await;
        assert!(matches!(got, Err(PasswordChangeError::Locked { .. })));
    }

    #[tokio::test]
    async fn managed_refused_before_verification() {
        let (_dir, svc) = service(true).await;
        assert!(svc.password_managed());
        let got = svc.change_password("wrong-current-password", NEW).await;
        assert!(matches!(got, Err(PasswordChangeError::Managed)));
        svc.verify_admin(OLD).await.unwrap();
    }
}
