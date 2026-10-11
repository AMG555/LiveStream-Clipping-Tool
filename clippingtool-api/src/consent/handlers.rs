//! Consent HTTP handlers.
//!
//! Routes:
//! ```text
//! GET  /v1/consent/:org_id              — list current consent state for user in org
//! POST /v1/consent/:org_id              — grant consent for one or more purposes
//! DELETE /v1/consent/:org_id/:purpose   — withdraw consent for a specific purpose
//! ```
//!
//! All routes require a valid Supabase Auth JWT (applied by the router middleware).
//!
//! ## DPDP Act obligations
//!
//! - §6(1):  Consent is per-purpose, not blanket.
//! - §6(4):  Withdrawal is as easy as granting — single DELETE call.
//! - §6(7):  Records are immutable in DB (soft delete via `withdrawn_at`).

use axum::{
    extract::{ConnectInfo, Path, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use uuid::Uuid;
use validator::Validate;

use crate::{
    auth::middleware::AuthUser,
    errors::{ApiResult, AppError},
    infrastructure::AppState,
};
use super::service::{self, ConsentPurpose, ConsentRecord};

/// Mount consent routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/:org_id", get(list_handler))
        .route("/:org_id", post(grant_handler))
        .route("/:org_id/:purpose", delete(withdraw_handler))
}

// ── Request / Response types ──────────────────────────────────────────────────

#[derive(Debug, Deserialize, Validate)]
pub struct GrantConsentRequest {
    /// One or more purposes to grant consent for.
    /// Each must be a valid `ConsentPurpose` string.
    #[validate(length(min = 1))]
    pub purposes: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ConsentRecordResponse {
    pub id:              Uuid,
    pub purpose:         String,
    pub purpose_label:   String,
    pub is_active:       bool,
    pub granted_at:      String,
    pub withdrawn_at:    Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ConsentListResponse {
    pub consents: Vec<ConsentRecordResponse>,
}

impl From<ConsentRecord> for ConsentRecordResponse {
    fn from(r: ConsentRecord) -> Self {
        let purpose_enum = ConsentPurpose::from_str(&r.purpose);
        let purpose_label = purpose_enum
            .as_ref()
            .map(|p| p.label().to_string())
            .unwrap_or_else(|| r.purpose.clone());

        Self {
            id:            r.id,
            purpose:       r.purpose.clone(),
            purpose_label,
            is_active:     r.is_active(),
            granted_at:    r.granted_at.to_rfc3339(),
            withdrawn_at:  r.withdrawn_at.map(|t| t.to_rfc3339()),
        }
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Extract the real client IP address, preferring Cloudflare's `CF-Connecting-IP` header,
/// then `X-Forwarded-For`, then the direct socket address.
///
/// Never log this value — it is stored only in the consent record for audit purposes.
fn extract_ip(headers: &HeaderMap, addr: Option<SocketAddr>) -> String {
    if let Some(cf_ip) = headers.get("CF-Connecting-IP").and_then(|v| v.to_str().ok()) {
        return cf_ip.to_string();
    }
    if let Some(fwd) = headers.get("X-Forwarded-For").and_then(|v| v.to_str().ok()) {
        // Take the first (leftmost) IP which is the client's actual address
        return fwd.split(',').next().unwrap_or("unknown").trim().to_string();
    }
    addr.map(|a| a.ip().to_string()).unwrap_or_else(|| "unknown".to_string())
}

fn extract_user_agent(headers: &HeaderMap) -> String {
    headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("unknown")
        .chars()
        .take(512) // cap length — stored in TEXT column
        .collect()
}

/// Parse a purpose string into a `ConsentPurpose` enum.
/// Returns `AppError::Validation` for unknown values.
fn parse_purpose(s: &str) -> ApiResult<ConsentPurpose> {
    ConsentPurpose::from_str(s)
        .ok_or_else(|| AppError::Validation(format!(
            "unknown consent purpose '{}'. Valid values: \
             platform_service, service_notifications, marketing_communications, \
             analytics_improvement, third_party_integrations",
            s
        )))
}

// ── Handlers ──────────────────────────────────────────────────────────────────

/// `GET /v1/consent/:org_id`
///
/// Returns all consent records for the authenticated user in the specified organization.
/// Includes both active and withdrawn records to support a complete audit trail.
#[tracing::instrument(skip(state, user), fields(org_id = %org_id, user_id = %user.auth_user_id))]
async fn list_handler(
    State(state): State<AppState>,
    Path(org_id): Path<Uuid>,
    user: AuthUser,
) -> ApiResult<Json<ConsentListResponse>> {
    let records = service::list(&state.db, &user.auth_user_id, org_id).await?;

    let consents = records.into_iter().map(ConsentRecordResponse::from).collect();

    Ok(Json(ConsentListResponse { consents }))
}

/// `POST /v1/consent/:org_id`
///
/// Grants consent for one or more purposes. Idempotent.
///
/// Body: `{ "purposes": ["service_notifications", "analytics_improvement"] }`
///
/// Returns the granted consent records.
#[tracing::instrument(
    skip(state, user, headers, addr, body),
    fields(org_id = %org_id, user_id = %user.auth_user_id)
)]
async fn grant_handler(
    State(state): State<AppState>,
    Path(org_id): Path<Uuid>,
    user: AuthUser,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<GrantConsentRequest>,
) -> ApiResult<(StatusCode, Json<ConsentListResponse>)> {
    body.validate().map_err(|e| AppError::Validation(e.to_string()))?;

    let ip = extract_ip(&headers, Some(addr));
    let ua = extract_user_agent(&headers);

    let mut granted = Vec::new();

    for purpose_str in &body.purposes {
        let purpose = parse_purpose(purpose_str)?;
        let record = service::grant(
            &state.db,
            &user.auth_user_id,
            org_id,
            purpose,
            &ip,
            &ua,
        ).await?;
        granted.push(ConsentRecordResponse::from(record));
    }

    Ok((StatusCode::CREATED, Json(ConsentListResponse { consents: granted })))
}

/// `DELETE /v1/consent/:org_id/:purpose`
///
/// Withdraws consent for a specific purpose.
/// Returns `404` if no active consent exists for that purpose.
/// Per DPDP §6(4): withdrawal must be as easy as granting.
#[tracing::instrument(
    skip(state, user),
    fields(org_id = %org_id, purpose = %purpose_str, user_id = %user.auth_user_id)
)]
async fn withdraw_handler(
    State(state): State<AppState>,
    Path((org_id, purpose_str)): Path<(Uuid, String)>,
    user: AuthUser,
) -> ApiResult<Json<ConsentRecordResponse>> {
    let purpose = parse_purpose(&purpose_str)?;

    let record = service::withdraw(
        &state.db,
        &user.auth_user_id,
        org_id,
        purpose,
    ).await?;

    Ok(Json(ConsentRecordResponse::from(record)))
}
