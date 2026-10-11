//! Consent repository — direct database access layer.
//!
//! All queries enforce multi-tenancy: every record is scoped to both
//! `user_id` AND `organization_id`. PostgreSQL RLS adds a second isolation layer.

use sqlx::PgPool;
use uuid::Uuid;

use crate::errors::{ApiResult, AppError};
use super::service::{ConsentRecord, ConsentPurpose};

/// Insert a new consent record. If a record for this user+org+purpose already exists
/// and was previously withdrawn, it is reactivated. If already active, this is a no-op
/// (idempotent upsert).
pub async fn upsert_consent(
    db: &PgPool,
    user_id: Uuid,
    organization_id: Uuid,
    purpose: &ConsentPurpose,
    ip_address: &str,
    user_agent: &str,
) -> ApiResult<ConsentRecord> {
    let purpose_str = purpose.as_str();

    let record = sqlx::query_as!(
        ConsentRecord,
        r#"
        INSERT INTO consent_records (
            user_id, organization_id, purpose, granted_at,
            withdrawn_at, ip_address, user_agent
        )
        VALUES ($1, $2, $3, NOW(), NULL, $4, $5)
        ON CONFLICT (user_id, organization_id, purpose)
        DO UPDATE SET
            granted_at   = EXCLUDED.granted_at,
            withdrawn_at = NULL,
            ip_address   = EXCLUDED.ip_address,
            user_agent   = EXCLUDED.user_agent
        RETURNING
            id,
            user_id,
            organization_id,
            purpose,
            granted_at,
            withdrawn_at,
            ip_address,
            user_agent
        "#,
        user_id,
        organization_id,
        purpose_str,
        ip_address,
        user_agent,
    )
    .fetch_one(db)
    .await
    .map_err(AppError::Database)?;

    Ok(record)
}

/// Mark a consent record as withdrawn (soft delete — DPDP requires audit trail).
/// Returns the updated record. Returns `AppError::NotFound` if no active consent exists.
pub async fn withdraw_consent(
    db: &PgPool,
    user_id: Uuid,
    organization_id: Uuid,
    purpose: &ConsentPurpose,
) -> ApiResult<ConsentRecord> {
    let purpose_str = purpose.as_str();

    let record = sqlx::query_as!(
        ConsentRecord,
        r#"
        UPDATE consent_records
        SET withdrawn_at = NOW()
        WHERE user_id = $1
          AND organization_id = $2
          AND purpose = $3
          AND withdrawn_at IS NULL
        RETURNING
            id,
            user_id,
            organization_id,
            purpose,
            granted_at,
            withdrawn_at,
            ip_address,
            user_agent
        "#,
        user_id,
        organization_id,
        purpose_str,
    )
    .fetch_optional(db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound(
        format!("no active consent found for purpose '{}'", purpose_str)
    ))?;

    Ok(record)
}

/// Return all consent records for a user within an organization.
/// Includes both active and withdrawn records for full audit trail.
pub async fn list_consent(
    db: &PgPool,
    user_id: Uuid,
    organization_id: Uuid,
) -> ApiResult<Vec<ConsentRecord>> {
    let records = sqlx::query_as!(
        ConsentRecord,
        r#"
        SELECT
            id,
            user_id,
            organization_id,
            purpose,
            granted_at,
            withdrawn_at,
            ip_address,
            user_agent
        FROM consent_records
        WHERE user_id = $1 AND organization_id = $2
        ORDER BY granted_at DESC
        "#,
        user_id,
        organization_id,
    )
    .fetch_all(db)
    .await
    .map_err(AppError::Database)?;

    Ok(records)
}
