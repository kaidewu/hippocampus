use async_trait::async_trait;
use sqlx::Row;
use uuid::Uuid;

use super::{PgStorage, uuid_col};
use crate::storage::{
    CloudAuthStore, Contact, NewToken, ReplaceOutcome, RevokeOutcome, StorageError,
    TokenReplacement, TokenRow,
};

#[async_trait]
impl CloudAuthStore for PgStorage {
    async fn insert_admin_if_absent(&self, phc: &str, now: i64) -> Result<bool, StorageError> {
        let mut tx = self.begin_locked().await?;
        let done = sqlx::query(
            "INSERT INTO admin_credential (id, phc, updated_at) VALUES (1, $1, $2) \
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(phc)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(done.rows_affected() == 1)
    }

    async fn set_admin(&self, phc: &str, now: i64) -> Result<(), StorageError> {
        let mut tx = self.begin_locked().await?;
        sqlx::query(
            "INSERT INTO admin_credential (id, phc, updated_at) VALUES (1, $1, $2) \
             ON CONFLICT (id) DO UPDATE SET phc = excluded.phc, updated_at = excluded.updated_at",
        )
        .bind(phc)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn admin_phc(&self) -> Result<Option<String>, StorageError> {
        Ok(
            sqlx::query_scalar("SELECT phc FROM admin_credential WHERE id = 1")
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    async fn insert_token(&self, token: &NewToken) -> Result<(), StorageError> {
        let mut tx = self.begin_locked().await?;
        sqlx::query(
            "INSERT INTO device_tokens (digest, token_id, name, created_at) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(&token.digest[..])
        .bind(token.token_id)
        .bind(&token.name)
        .bind(token.created_at)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn active_token(&self, digest: &[u8; 32]) -> Result<Option<Uuid>, StorageError> {
        Ok(sqlx::query_scalar(
            "SELECT token_id FROM device_tokens WHERE digest = $1 AND revoked_at IS NULL",
        )
        .bind(&digest[..])
        .fetch_optional(&self.pool)
        .await?)
    }

    async fn record_contact(&self, token_id: Uuid, contact: &Contact) -> Result<(), StorageError> {
        sqlx::query(
            "UPDATE device_tokens SET last_seen_at = $2, \
             pull_cursor = COALESCE($3::bigint, pull_cursor), \
             device_id = COALESCE($4::text, device_id) WHERE token_id = $1",
        )
        .bind(token_id)
        .bind(contact.at)
        .bind(contact.pull_cursor)
        .bind(&contact.device_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_tokens(&self) -> Result<Vec<TokenRow>, StorageError> {
        sqlx::query(
            "SELECT token_id, name, created_at, revoked_at, last_seen_at, pull_cursor, device_id \
             FROM device_tokens ORDER BY created_at, token_id",
        )
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(|row| {
            Ok(TokenRow {
                token_id: uuid_col(row, "token_id")?,
                name: row.try_get("name")?,
                created_at: row.try_get("created_at")?,
                revoked_at: row.try_get("revoked_at")?,
                last_seen_at: row.try_get("last_seen_at")?,
                pull_cursor: row.try_get("pull_cursor")?,
                device_id: row.try_get("device_id")?,
            })
        })
        .collect()
    }

    async fn revoke_token(&self, token_id: Uuid, now: i64) -> Result<RevokeOutcome, StorageError> {
        let mut tx = self.begin_locked().await?;
        let done = sqlx::query(
            "UPDATE device_tokens SET revoked_at = $2 WHERE token_id = $1 AND revoked_at IS NULL",
        )
        .bind(token_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if done.rows_affected() == 1 {
            tx.commit().await?;
            return Ok(RevokeOutcome::Revoked);
        }
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM device_tokens WHERE token_id = $1)")
                .bind(token_id)
                .fetch_one(&mut *tx)
                .await?;
        tx.commit().await?;
        Ok(if exists {
            RevokeOutcome::AlreadyRevoked
        } else {
            RevokeOutcome::NotFound
        })
    }

    async fn replace_token(&self, r: &TokenReplacement) -> Result<ReplaceOutcome, StorageError> {
        let mut tx = self.begin_locked().await?;
        let phc: Option<String> =
            sqlx::query_scalar("SELECT phc FROM admin_credential WHERE id = 1")
                .fetch_optional(&mut *tx)
                .await?;
        if phc.as_deref() != Some(r.verified_phc.as_str()) {
            return Ok(ReplaceOutcome::PasswordChanged);
        }
        let presented = sqlx::query("SELECT token_id, name FROM device_tokens WHERE digest = $1")
            .bind(&r.presented[..])
            .fetch_optional(&mut *tx)
            .await?;
        let Some(presented) = presented else {
            return Ok(ReplaceOutcome::UnknownToken);
        };
        let old = uuid_col(&presented, "token_id")?;
        let name: String = presented.try_get("name")?;
        sqlx::query(
            "UPDATE device_tokens SET revoked_at = $1 \
             WHERE revoked_at IS NULL AND (digest = $2 OR device_id = $3)",
        )
        .bind(r.now)
        .bind(&r.presented[..])
        .bind(&r.device_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO device_tokens (digest, token_id, name, created_at, device_id) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(&r.digest[..])
        .bind(r.token_id)
        .bind(name)
        .bind(r.now)
        .bind(&r.device_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(ReplaceOutcome::Replaced { old })
    }
}
