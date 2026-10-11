//! Data rights service — business logic for DPDP Act §12-§16 rights.

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::errors::{ApiResult, AppError};
use super::repository;

// ── Domain types ──────────────────────────────────────────────────────────────

/// The type of data principal right being exercised.
/// Maps directly to DPDP Act sections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataRightType {
    /// §12: Request a summary of what personal data is held and how it is used.
    Access,
    /// §13: Request correction of inaccurate personal data.
    Correction,
    /// §13: Request erasure of personal data (right to be forgotten).
    Erasure,
    /// Portability: export personal data in a machine-readable format.
    Portability,
    /// §14: File a complaint / escalation with the grievance officer.
    Grievance,
}

impl DataRightType {
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "access"      => Some(Self::Access),
            "correction"  => Some(Self::Correction),
            "erasure"     => Some(Self::Erasure),
            "portability" => Some(Self::Portability),
            "grievance"   => Some(Self::Grievance),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Access      => "access",
            Self::Correction  => "correction",
            Self::Erasure     => "erasure",
            Self::Portability => "portability",
            Self::Grievance   => "grievance",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Access      => "Right to Access",
            Self::Correction  => "Right to Correction",
            Self::Erasure     => "Right to Erasure",
            Self::Portability => "Right to Data Portability",
            Self::Grievance   => "Grievance Redressal",
        }
    }

    /// SLA in hours per DPDP Act / platform commitment.
    pub fn sla_hours(&self) -> u32 {
        match self {
            Self::Grievance   => 72,   // §14 — urgent
            Self::Erasure     => 72,   // §13(2)
            Self::Access      => 168,  // 7 days
            Self::Correction  => 168,
            Self::Portability => 168,
        }
    }
}

/// Request status lifecycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestStatus {
    Submitted,
    Acknowledged,
    InReview,
    Completed,
    Rejected,
}

impl RequestStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Submitted    => "submitted",
            Self::Acknowledged => "acknowledged",
            Self::InReview     => "in_review",
            Self::Completed    => "completed",
            Self::Rejected     => "rejected",
        }
    }
}

/// A data rights request record returned by repository queries.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DataRightsRequest {
    pub id:              Uuid,
    pub user_id:         Uuid,
    pub organization_id: Uuid,
    pub right_type:      String,
    pub status:          String,
    pub description:     Option<String>,
    pub submitted_at:    DateTime<Utc>,
    pub updated_at:      DateTime<Utc>,
    pub resolved_at:     Option<DateTime<Utc>>,
    pub resolution_note: Option<String>,
}

// ── Service functions ─────────────────────────────────────────────────────────

/// Resolve internal user UUID from Supabase Auth UUID (`auth_user_id`).
async fn resolve_user_id(db: &PgPool, auth_user_id: &str) -> ApiResult<Uuid> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM users WHERE auth_user_id = $1"
    )
    .bind(auth_user_id)
    .fetch_optional(db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("user not found".to_string()))
}

/// Submit a new data rights request.
///
/// Per DPDP Act §13(2), requests must be acknowledged within 72 hours.
/// The initial status is always `submitted`. Operations staff process it
/// and update the status via internal tooling.
pub async fn submit_request(
    db: &PgPool,
    auth_user_id: &str,
    organization_id: Uuid,
    right_type: DataRightType,
    description: Option<String>,
) -> ApiResult<DataRightsRequest> {
    let user_id = resolve_user_id(db, auth_user_id).await?;

    let request = repository::insert_request(
        db,
        user_id,
        organization_id,
        &right_type,
        description.as_deref(),
    ).await?;

    tracing::info!(
        user_id    = %user_id,
        org_id     = %organization_id,
        right_type = right_type.as_str(),
        request_id = %request.id,
        sla_hours  = right_type.sla_hours(),
        "data rights request submitted"
    );

    Ok(request)
}

/// List all data rights requests for a user within an organization.
pub async fn list_requests(
    db: &PgPool,
    auth_user_id: &str,
    organization_id: Uuid,
) -> ApiResult<Vec<DataRightsRequest>> {
    let user_id = resolve_user_id(db, auth_user_id).await?;
    repository::list_requests(db, user_id, organization_id).await
}
