//! HTTP handlers for the branding domain.
//!
//! Phase 2 stub — returns HTTP 501 Not Implemented.
//! See `branding/mod.rs` for the planned Phase 2 implementation.
//!
//! Routes are mounted in `src/infrastructure/router.rs`.

use axum::{http::StatusCode, response::IntoResponse, routing::get, Json, Router};
use crate::infrastructure::AppState;

/// Mount branding routes onto a router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_handler))
}

/// GET /v1/branding — list branding presets for the authenticated organization.
///
/// Phase 2 stub. Returns 501 until the branding preset CRUD layer is implemented.
async fn list_handler() -> impl IntoResponse {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({
            "error": "not_implemented",
            "message": "Branding preset management is planned for Phase 2.",
            "domain": "branding"
        })),
    )
}
