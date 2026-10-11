//! Data rights HTTP handlers.
//!
//! Routes:
//! ```text
//! GET  /v1/data-rights-requests/:org_id   — list requests for authenticated user
//! POST /v1/data-rights-requests/:org_id   — submit a new data rights request
//! ```
//!
//! ## DPDP Act compliance
//!
//! - §12: Access right surfaced via `right_type = "access"`
//! - §13: Correction/erasure via `right_type = "correction"` / `"erasure"`
//! - §14: Grievance via `right_type = "grievance"` (72-hour SLA)
//! - All requests are immutable once created; status updated by ops team.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use validator::Validate;

use crate::{
    auth::middleware::AuthUser,
    errors::{ApiResult, AppError},
    infrastructure::AppState,
};
use super::service::{self, DataRightType, DataRightsRequest};

/// Mount data rights routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/:org_id", get(list_handler))
        .route("/:org_id", post(submit_handler))
}

// ── Request / Response types ──────────────────────────────────────────────────

#[derive(Debug, Deserialize, Validate)]
pub struct SubmitDataRightsRequest {
    /// Must be one of: access, correction, erasure, portability, grievance
    #[validate(length(min = 1, max = 64))]
    pub right_type: String,

    /// Optional free-text description from the user explaining the request.
    /// Validated against maximum length to prevent abuse.
    #[validate(length(max = 4000))]
    pub description: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DataRightsRequestResponse {
    pub id:              Uuid,
    pub right_type:      String,
    pub right_type_label: String,
    pub status:          String,
    pub description:     Option<String>,
    pub submitted_at:    String,
    pub updated_at:      String,
    pub resolved_at:     Option<String>,
    pub resolution_note: Option<String>,
    pub sla_hours:       u32,
}

#[derive(Debug, Serialize)]
pub struct DataRightsListResponse {
    pub requests: Vec<DataRightsRequestResponse>,
}

impl DataRightsRequestResponse {
    fn from_record(r: DataRightsRequest) -> Self {
        let right_type_enum = DataRightType::from_str(&r.right_type);
        let label = right_type_enum.as_ref().map(|t| t.label().to_string())
            .unwrap_or_else(|| r.right_type.clone());
        let sla = right_type_enum.map(|t| t.sla_hours()).unwrap_or(168);

        Self {
            id:               r.id,
            right_type:       r.right_type,
            right_type_label: label,
            status:           r.status,
            description:      r.description,
            submitted_at:     r.submitted_at.to_rfc3339(),
            updated_at:       r.updated_at.to_rfc3339(),
            resolved_at:      r.resolved_at.map(|t| t.to_rfc3339()),
            resolution_note:  r.resolution_note,
            sla_hours:        sla,
        }
    }
}

// ── Handlers ──────────────────────────────────────────────────────────────────

/// `GET /v1/data-rights-requests/:org_id`
///
/// Lists all data rights requests submitted by the authenticated user in the org.
#[tracing::instrument(skip(state, user), fields(org_id = %org_id, user_id = %user.auth_user_id))]
async fn list_handler(
    State(state): State<AppState>,
    Path(org_id): Path<Uuid>,
    user: AuthUser,
) -> ApiResult<Json<DataRightsListResponse>> {
    let records = service::list_requests(&state.db, &user.auth_user_id, org_id).await?;

    let requests = records
        .into_iter()
        .map(DataRightsRequestResponse::from_record)
        .collect();

    Ok(Json(DataRightsListResponse { requests }))
}

/// `POST /v1/data-rights-requests/:org_id`
///
/// Submits a new data rights request.
///
/// Body: `{ "right_type": "erasure", "description": "Please delete all my personal data." }`
///
/// Returns 202 Accepted — the request has been received and will be processed
/// within the SLA defined by `sla_hours` in the response.
#[tracing::instrument(
    skip(state, user, body),
    fields(org_id = %org_id, user_id = %user.auth_user_id)
)]
async fn submit_handler(
    State(state): State<AppState>,
    Path(org_id): Path<Uuid>,
    user: AuthUser,
    Json(body): Json<SubmitDataRightsRequest>,
) -> ApiResult<(StatusCode, Json<DataRightsRequestResponse>)> {
    body.validate().map_err(|e| AppError::Validation(e.to_string()))?;

    // Validate right_type before delegating to service
    let right_type = DataRightType::from_str(&body.right_type)
        .ok_or_else(|| AppError::Validation(format!(
            "unknown right_type '{}'. Valid values: \
             access, correction, erasure, portability, grievance",
            body.right_type
        )))?;

    let record = service::submit_request(
        &state.db,
        &user.auth_user_id,
        org_id,
        right_type,
        body.description,
    ).await?;

    Ok((
        StatusCode::ACCEPTED,
        Json(DataRightsRequestResponse::from_record(record)),
    ))
}
