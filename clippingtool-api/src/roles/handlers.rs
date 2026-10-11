//! HTTP handlers for the roles domain.
//!
//! Phase 2 stub — returns HTTP 501 Not Implemented.
//! See `roles/mod.rs` for the planned Phase 2 implementation.
//!
//! Routes are mounted in `src/infrastructure/router.rs`.
//!
//! NOTE: Role enforcement is already active via `auth/rbac.rs`.
//! This endpoint exposes the role management API (assign/revoke),
//! which is Phase 2 work. Current role assignment is via
//! `organizations/handlers.rs` membership endpoints.

use axum::{http::StatusCode, response::IntoResponse, routing::get, Json, Router};
use crate::infrastructure::AppState;

/// Mount roles routes onto a router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_handler))
}

/// GET /v1/roles — list available roles.
///
/// Phase 2 stub. Returns 501 until the role management API is implemented.
/// Role enforcement is active; this is the management/introspection surface.
async fn list_handler() -> impl IntoResponse {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({
            "error": "not_implemented",
            "message": "Role management API is planned for Phase 2. Role enforcement is already active.",
            "domain": "roles"
        })),
    )
}
