//! Consent service — business logic layer.
//!
//! Sits between HTTP handlers and the repository. Responsible for:
//! - Resolving the internal user_id from a Supabase Auth JWT subject
//! - Validating that the requesting user is a member of the target organization
//! - Delegating to the repository for all DB mutations
//! - Emitting structured audit log events

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::errors::{ApiResult, AppError};
use super::repository;

// ── Domain types ──────────────────────────────────────────────────────────────

/// A consent purpose as defined by the DPDP Act requirement for specific,
/// granular consent (§6). Each purpose maps to a discrete checkbox in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsentPurpose {
    /// Core platform functionality — always required (shown as informational only).
    PlatformService,
    /// Transactional and system notifications (stream alerts, export complete).
    ServiceNotifications,
    /// Marketing emails and product updates.
    MarketingCommunications,
    /// Anonymised analytics used to improve the product.
    AnalyticsImprovement,
    /// Sharing with third-party integrations connected by the user.
    ThirdPartyIntegrations,
}

impl ConsentPurpose {
    /// Parse from the string representation stored in the database.
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "platform_service"         => Some(Self::PlatformService),
            "service_notifications"    => Some(Self::ServiceNotifications),
            "marketing_communications" => Some(Self::MarketingCommunications),
            "analytics_improvement"    => Some(Self::AnalyticsImprovement),
            "third_party_integrations" => Some(Self::ThirdPartyIntegrations),
            _ => None,
        }
    }

    /// Return the canonical database string for this purpose.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PlatformService          => "platform_service",
            Self::ServiceNotifications     => "service_notifications",
            Self::MarketingCommunications  => "marketing_communications",
            Self::AnalyticsImprovement     => "analytics_improvement",
            Self::ThirdPartyIntegrations   => "third_party_integrations",
        }
    }

    /// Human-readable label for display in API responses.
    pub fn label(&self) -> &'static str {
        match self {
            Self::PlatformService          => "Platform Service",
            Self::ServiceNotifications     => "Service Notifications",
            Self::MarketingCommunications  => "Marketing & Product Updates",
            Self::AnalyticsImprovement     => "Product Analytics",
            Self::ThirdPartyIntegrations   => "Third-Party Integrations",
        }
    }
}

/// A consent record as returned by the repository / API.
/// `sqlx::FromRow` is derived so queries can map rows directly.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ConsentRecord {
    pub id:              Uuid,
    pub user_id:         Uuid,
    pub organization_id: Uuid,
    pub purpose:         String,
    pub granted_at:      DateTime<Utc>,
    pub withdrawn_at:    Option<DateTime<Utc>>,
    /// Stored for audit; never returned in list responses (returned only on grant).
    pub ip_address:      String,
    pub user_agent:      String,
}

impl ConsentRecord {
    /// Returns `true` if this consent is currently active (not withdrawn).
    pub fn is_active(&self) -> bool {
        self.withdrawn_at.is_none()
    }
}

// ── Service functions ─────────────────────────────────────────────────────────

/// Resolve the internal UUID for a user from their Supabase Auth UUID (`auth_user_id`).
/// Returns `AppError::NotFound` if the user has not been synced yet.
pub async fn resolve_user_id(db: &PgPool, auth_user_id: &str) -> ApiResult<Uuid> {
    let id = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM users WHERE auth_user_id = $1"
    )
    .bind(auth_user_id)
    .fetch_optional(db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("user not found".to_string()))?;

    Ok(id)
}

/// Assert that a user is a member of an organization.
/// Returns `AppError::NotOrgMember` if they are not.
pub async fn assert_org_member(
    db: &PgPool,
    user_id: Uuid,
    organization_id: Uuid,
) -> ApiResult<()> {
    let is_member = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(
            SELECT 1 FROM memberships
            WHERE organization_id = $1 AND user_id = $2
        )"
    )
    .bind(organization_id)
    .bind(user_id)
    .fetch_one(db)
    .await
    .map_err(AppError::Database)?;

    if !is_member {
        return Err(AppError::NotOrgMember);
    }
    Ok(())
}

/// Grant consent for a purpose.
/// Idempotent: granting already-active consent is a no-op that returns the existing record.
pub async fn grant(
    db: &PgPool,
    auth_user_id: &str,
    organization_id: Uuid,
    purpose: ConsentPurpose,
    ip_address: &str,
    user_agent: &str,
) -> ApiResult<ConsentRecord> {
    let user_id = resolve_user_id(db, auth_user_id).await?;
    assert_org_member(db, user_id, organization_id).await?;

    let record = repository::upsert_consent(
        db, user_id, organization_id, &purpose, ip_address, user_agent,
    ).await?;

    tracing::info!(
        user_id    = %user_id,
        org_id     = %organization_id,
        purpose    = purpose.as_str(),
        "consent granted"
    );

    Ok(record)
}

/// Withdraw previously granted consent.
/// Returns `AppError::NotFound` if no active consent exists for the purpose.
pub async fn withdraw(
    db: &PgPool,
    auth_user_id: &str,
    organization_id: Uuid,
    purpose: ConsentPurpose,
) -> ApiResult<ConsentRecord> {
    let user_id = resolve_user_id(db, auth_user_id).await?;
    assert_org_member(db, user_id, organization_id).await?;

    let record = repository::withdraw_consent(db, user_id, organization_id, &purpose).await?;

    tracing::info!(
        user_id = %user_id,
        org_id  = %organization_id,
        purpose = purpose.as_str(),
        "consent withdrawn"
    );

    Ok(record)
}

/// Return all consent records for the user in an org (active + withdrawn for audit).
pub async fn list(
    db: &PgPool,
    auth_user_id: &str,
    organization_id: Uuid,
) -> ApiResult<Vec<ConsentRecord>> {
    let user_id = resolve_user_id(db, auth_user_id).await?;
    assert_org_member(db, user_id, organization_id).await?;

    repository::list_consent(db, user_id, organization_id).await
}
