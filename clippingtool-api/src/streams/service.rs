//! Business logic for the streams domain.
//!
//! This service layer extracts testable, handler-independent logic from
//! `streams/handlers.rs`. Handlers call these methods and deal only with
//! HTTP concerns (request parsing, response serialization, error mapping).
//!
//! # What belongs here
//! - Quota enforcement (pure DB + business rule)
//! - Stream key generation (cryptographic, no HTTP context)
//! - Stream key masking (pure string transform)
//!
//! # What stays in handlers
//! - Axum extractor usage (`State`, `Path`, `Json`, `Query`)
//! - HTTP response construction (`Json(json!{...})`)
//! - Orchestrator calls (stateful, require `AppState`)
//!
//! See `clips/service.rs` for the full service pattern reference.

use anyhow::Result;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sqlx::PgPool;
use uuid::Uuid;

use crate::errors::AppError;

pub struct StreamsService {
    db: PgPool,
}

impl StreamsService {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    /// Check whether an organization is within its stream quota.
    ///
    /// Returns `Ok(())` if the org has capacity, or `Err(AppError::PlanLimitReached)`
    /// if the quota would be exceeded by creating one more stream.
    ///
    /// Quota is based on total non-deleted channel count, not concurrent live count.
    /// A stopped/idle channel occupies a quota slot — delete it to free capacity.
    ///
    /// If the org has no quota record, the check is skipped (no limit enforced).
    pub async fn check_stream_quota(&self, org_id: Uuid) -> Result<(), AppError> {
        let quota = sqlx::query_scalar!(
            "SELECT max_concurrent_streams FROM organization_quotas WHERE organization_id = $1",
            org_id,
        )
        .fetch_optional(&self.db)
        .await
        .map_err(AppError::Database)?;

        let Some(max) = quota else { return Ok(()); };

        let total: i64 = sqlx::query_scalar!(
            "SELECT COUNT(*) FROM streams WHERE organization_id = $1 AND deleted_at IS NULL",
            org_id,
        )
        .fetch_one(&self.db)
        .await
        .map_err(AppError::Database)?
        .unwrap_or(0);

        if total >= max as i64 {
            tracing::warn!(
                org_id  = %org_id,
                limit   = max,
                current = total,
                "channel quota exceeded"
            );
            return Err(AppError::PlanLimitReached);
        }

        Ok(())
    }

    /// Generate a cryptographically random, URL-safe stream key.
    ///
    /// Produces 32 URL-safe base64 characters from 24 random bytes.
    /// Suitable for use as an RTMP/SRT stream identifier.
    pub fn generate_stream_key() -> String {
        let key_bytes: [u8; 24] = rand::random();
        URL_SAFE_NO_PAD.encode(key_bytes)
    }

    /// Mask a stream key for display — shows only the first 8 characters.
    ///
    /// Example: `"abcdefgh1234..."` → `"abcdefgh****"`
    ///
    /// Never expose the full key after stream creation. This hint lets users
    /// identify which key is in use without revealing the secret.
    pub fn mask_stream_key(key: &str) -> String {
        format!("{}****", &key[..8.min(key.len())])
    }
}

#[cfg(test)]
mod tests {
    use super::StreamsService;

    #[test]
    fn generate_stream_key_is_url_safe_and_non_empty() {
        let key = StreamsService::generate_stream_key();
        assert!(!key.is_empty());
        // URL-safe base64: only A-Z, a-z, 0-9, -, _
        assert!(key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "stream key contains non-URL-safe characters: {key}");
        // 24 bytes → 32 base64 chars (URL_SAFE_NO_PAD)
        assert_eq!(key.len(), 32, "expected 32-char key, got {} chars", key.len());
    }

    #[test]
    fn generate_stream_key_is_unique() {
        // Vanishingly unlikely to collide; failure would indicate broken PRNG
        let k1 = StreamsService::generate_stream_key();
        let k2 = StreamsService::generate_stream_key();
        assert_ne!(k1, k2, "two consecutive keys should not be equal");
    }

    #[test]
    fn mask_stream_key_hides_secret() {
        let key = "abcdefgh12345678";
        let masked = StreamsService::mask_stream_key(key);
        assert!(masked.starts_with("abcdefgh"), "prefix should be preserved");
        assert!(masked.ends_with("****"), "suffix should be masked");
        assert!(!masked.contains("12345678"), "secret suffix must not appear");
    }

    #[test]
    fn mask_stream_key_handles_short_key() {
        // Keys shorter than 8 chars should not panic
        let key = "abc";
        let masked = StreamsService::mask_stream_key(key);
        assert_eq!(masked, "abc****");
    }
}
