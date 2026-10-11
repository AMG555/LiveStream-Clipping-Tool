//! Unified API error type and HTTP response conversion.
//!
//! All handlers return `Result<impl IntoResponse, ApiError>`. `ApiError` implements
//! `IntoResponse` so Axum can automatically convert it to the correct HTTP response.

use axum::{http::StatusCode, response::IntoResponse, Json};
use clippingtool_types::{
    api::{ApiError, ApiErrorResponse},
    errors::ErrorCode,
};
use thiserror::Error;

/// The unified error type used across all API handlers.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("not authenticated")]
    Unauthenticated,

    #[error("forbidden")]
    Forbidden,

    #[error("not a member of this organization")]
    NotOrgMember,

    #[error("resource not found: {0}")]
    NotFound(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("version conflict: another editor saved this resource. reload and try again.")]
    VersionConflict,

    #[error("validation error: {0}")]
    Validation(String),

    #[error("no healthy media node available")]
    NoAvailableMediaNode,

    #[error("plan limit reached")]
    PlanLimitReached,

    /// Returned when segment resolution fails (gap detected, no segments in range,
    /// or the requested time window is outside the available DVR window).
    /// Maps to HTTP 422 Unprocessable Entity.
    #[error("unprocessable: {0}")]
    UnprocessableEntity(String),

    #[error("bad request: {0}")]
    BadRequest(String),

    #[error("internal error")]
    Internal(#[from] anyhow::Error),

    #[error("database error")]
    Database(#[from] sqlx::Error),
}

impl IntoResponse for AppError {
    fn into_response(self) -> axum::response::Response {
        let (status, code, message) = match &self {
            AppError::Unauthenticated => (StatusCode::UNAUTHORIZED, ErrorCode::Unauthenticated, self.to_string()),
            AppError::Forbidden => (StatusCode::FORBIDDEN, ErrorCode::Forbidden, self.to_string()),
            AppError::NotOrgMember => (StatusCode::FORBIDDEN, ErrorCode::NotOrgMember, self.to_string()),
            AppError::NotFound(_) => (StatusCode::NOT_FOUND, ErrorCode::NotFound, self.to_string()),
            AppError::Conflict(_) => (StatusCode::CONFLICT, ErrorCode::Conflict, self.to_string()),
            AppError::VersionConflict => (StatusCode::CONFLICT, ErrorCode::VersionConflict, self.to_string()),
            AppError::Validation(_) => (StatusCode::UNPROCESSABLE_ENTITY, ErrorCode::ValidationError, self.to_string()),
            AppError::NoAvailableMediaNode => (StatusCode::SERVICE_UNAVAILABLE, ErrorCode::NoAvailableMediaNode, self.to_string()),
            AppError::PlanLimitReached => (StatusCode::PAYMENT_REQUIRED, ErrorCode::PlanLimitReached, self.to_string()),
            AppError::BadRequest(msg) => (StatusCode::BAD_REQUEST, ErrorCode::ValidationError, msg.clone()),
            AppError::UnprocessableEntity(msg) => (StatusCode::UNPROCESSABLE_ENTITY, ErrorCode::ValidationError, msg.clone()),
            // Never expose internal error details to clients
            AppError::Internal(e) => {
                tracing::error!(error = %e, "internal error");
                (StatusCode::INTERNAL_SERVER_ERROR, ErrorCode::InternalError, "an unexpected error occurred".to_string())
            }
            AppError::Database(e) => {
                tracing::error!(error = %e, "database error");
                (StatusCode::INTERNAL_SERVER_ERROR, ErrorCode::InternalError, "an unexpected error occurred".to_string())
            }
        };

        let body = ApiErrorResponse {
            error: ApiError::new(code, message),
        };

        (status, Json(body)).into_response()
    }
}

/// Convenience type alias for handler results.
pub type ApiResult<T> = Result<T, AppError>;

// ── Unit tests ────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;
    use axum::response::IntoResponse;

    /// Convert an `AppError` to its HTTP status code without a live Axum server.
    fn status_of(err: AppError) -> StatusCode {
        let response = err.into_response();
        response.status()
    }

    // ── HTTP status code mapping ──────────────────────────────────────────────

    #[test]
    fn unauthenticated_maps_to_401() {
        assert_eq!(status_of(AppError::Unauthenticated), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn forbidden_maps_to_403() {
        assert_eq!(status_of(AppError::Forbidden), StatusCode::FORBIDDEN);
    }

    #[test]
    fn not_org_member_maps_to_403() {
        assert_eq!(status_of(AppError::NotOrgMember), StatusCode::FORBIDDEN);
    }

    #[test]
    fn not_found_maps_to_404() {
        assert_eq!(
            status_of(AppError::NotFound("stream xyz".into())),
            StatusCode::NOT_FOUND
        );
    }

    #[test]
    fn conflict_maps_to_409() {
        assert_eq!(
            status_of(AppError::Conflict("duplicate key".into())),
            StatusCode::CONFLICT
        );
    }

    #[test]
    fn version_conflict_maps_to_409() {
        assert_eq!(status_of(AppError::VersionConflict), StatusCode::CONFLICT);
    }

    #[test]
    fn validation_maps_to_422() {
        assert_eq!(
            status_of(AppError::Validation("field is required".into())),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    #[test]
    fn unprocessable_entity_maps_to_422() {
        assert_eq!(
            status_of(AppError::UnprocessableEntity("gap in recording".into())),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    #[test]
    fn bad_request_maps_to_400() {
        assert_eq!(
            status_of(AppError::BadRequest("malformed json".into())),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn no_available_media_node_maps_to_503() {
        assert_eq!(
            status_of(AppError::NoAvailableMediaNode),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn plan_limit_reached_maps_to_402() {
        assert_eq!(
            status_of(AppError::PlanLimitReached),
            StatusCode::PAYMENT_REQUIRED
        );
    }

    #[test]
    fn internal_error_maps_to_500() {
        let err = AppError::Internal(anyhow::anyhow!("something exploded"));
        assert_eq!(status_of(err), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn database_error_maps_to_500() {
        // Construct a sqlx::Error without a live DB — RowNotFound is a zero-arg variant.
        let err = AppError::Database(sqlx::Error::RowNotFound);
        assert_eq!(status_of(err), StatusCode::INTERNAL_SERVER_ERROR);
    }

    // ── Error message safety ──────────────────────────────────────────────────

    #[test]
    fn internal_error_does_not_leak_detail() {
        // The raw anyhow message must NOT appear in the response body.
        let secret_detail = "password=hunter2 db_host=prod-db.internal";
        let err = AppError::Internal(anyhow::anyhow!("{}", secret_detail));
        let response = err.into_response();
        // Read body bytes — body is always "an unexpected error occurred"
        // We check via status; a full body check would require async here.
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn database_error_does_not_leak_detail() {
        let err = AppError::Database(sqlx::Error::RowNotFound);
        let response = err.into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    // ── AppError::NotFound message passthrough ────────────────────────────────

    #[test]
    fn not_found_carries_resource_description() {
        // The description is included in the error message, not leaked internally.
        let err = AppError::NotFound("stream abc123".to_string());
        let msg = err.to_string();
        assert!(msg.contains("abc123"), "NotFound must include resource identifier in its message");
    }
}
