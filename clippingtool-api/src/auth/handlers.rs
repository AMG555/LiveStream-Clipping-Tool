//! Auth handlers — public routes for the auth domain.
//!
//! With Supabase Auth, the API does not issue tokens. This module exposes:
//! - `GET /v1/auth/me` — return the current authenticated user's profile
//!   (requires Bearer token; used by the frontend to confirm session + seed the auth store)
//!
//! Login, register, password reset, MFA, OAuth, and session management
//! are all handled by Supabase Auth — either via the @supabase/supabase-js
//! browser SDK or Supabase's own endpoints.
//! ClippingTool's backend never receives passwords.

use axum::{extract::State, routing::get, Json, Router};
use serde::Serialize;

use crate::{
    auth::middleware::AuthUser,
    errors::ApiResult,
    infrastructure::AppState,
};

/// Mount auth routes onto the given router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/me", get(me_handler))
}

// ── Response types ────────────────────────────────────────────────────────────

#[derive(Serialize)]
struct MeResponse {
    id: String,
    /// Supabase Auth user UUID (sub claim). Stored as users.auth_user_id.
    auth_user_id: String,
    email: String,
    display_name: Option<String>,
    is_platform_admin: bool,
}

// ── Handlers ──────────────────────────────────────────────────────────────────

/// GET /v1/auth/me
///
/// Returns the currently authenticated user's profile.
/// Requires a valid Supabase Auth JWT in the Authorization header.
///
/// Used by the frontend to:
/// - Confirm the session is valid after page load
/// - Seed the auth store with the ClippingTool user UUID + email
async fn me_handler(
    user: AuthUser,
    State(state): State<AppState>,
) -> ApiResult<Json<MeResponse>> {
    let is_platform_admin = state.config.is_platform_admin(&user.email);
    Ok(Json(MeResponse {
        id:                user.id.to_string(),
        auth_user_id:      user.auth_user_id,
        email:             user.email,
        display_name:      user.display_name,
        is_platform_admin,
    }))
}
