//! Business logic for the destinations domain.
//!
//! This service layer extracts testable, handler-independent logic from
//! `destinations/handlers.rs`. Handlers call these methods and deal
//! only with HTTP concerns (request parsing, response serialization).
//!
//! # What belongs here
//! - Credential encryption/decryption orchestration
//! - Ownership verification (reusable by rotate-credentials handler)
//! - Platform validation helpers
//!
//! # What stays in handlers
//! - Axum extractors and response construction
//! - RBAC role checks (require AppState)

use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    config::Config,
    crypto::{encrypt_credential, decrypt_credential},
    errors::AppError,
};

pub struct DestinationsService {
    db:  PgPool,
    cfg: Config,
}

impl DestinationsService {
    pub fn new(db: PgPool, cfg: Config) -> Self {
        Self { db, cfg }
    }

    /// Verify that a destination exists and belongs to a user's org.
    ///
    /// Returns `(destination_id, org_id)` on success.
    /// Returns `AppError::NotFound` if the destination is deleted or not visible.
    pub async fn assert_owned(
        &self,
        destination_id: Uuid,
        user_id: Uuid,
    ) -> Result<Uuid, AppError> {
        let org_id: Option<Uuid> = sqlx::query_scalar!(
            r#"
            SELECT d.organization_id
            FROM   destinations d
            JOIN   memberships m ON m.organization_id = d.organization_id
            WHERE  d.id      = $1
              AND  m.user_id = $2
              AND  d.deleted_at IS NULL
            "#,
            destination_id,
            user_id,
        )
        .fetch_optional(&self.db)
        .await
        .map_err(AppError::Database)?;

        org_id.ok_or_else(|| AppError::NotFound("destination not found".into()))
    }

    /// Encrypt a credential string for storage.
    ///
    /// Wraps `crypto::encrypt_credential` to keep handlers free of config access.
    /// Returns a hex-encoded ciphertext string suitable for the DB `TEXT` column.
    pub fn encrypt(&self, plaintext: &str) -> Result<String, AppError> {
        encrypt_credential(&self.cfg.credential_encryption_key, plaintext)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("credential encryption failed: {}", e)))
    }

    /// Decrypt a credential string from storage.
    ///
    /// Wraps `crypto::decrypt_credential`. Returns the plaintext.
    /// Used by the publishing worker to obtain the RTMP push URL.
    pub fn decrypt(&self, ciphertext: &str) -> Result<String, AppError> {
        decrypt_credential(&self.cfg.credential_encryption_key, ciphertext)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("credential decryption failed: {}", e)))
    }
}

#[cfg(test)]
mod tests {
    // Encryption round-trip is tested in crypto/mod.rs.
    // Service-level tests are integration tests (require DB + config).
    #[test]
    fn placeholder() {}
}
