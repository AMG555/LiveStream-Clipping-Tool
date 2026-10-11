//! HTTP handlers for the users domain.
//!
//! Routes:
//!   GET  /v1/users/me      — return own profile
//!   PATCH /v1/users/me     — update own display_name (allowlisted field only)

use axum::{extract::State, routing::{get, patch}, Json, Router};
use serde_json::json;

use crate::{
    auth::middleware::AuthUser,
    errors::AppError,
    infrastructure::AppState,
    validation::{validate, UpdateUserProfileInput},
};

/// Mount users routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/me", get(get_me_handler))
        .route("/me", patch(patch_me_handler))
}

// ── GET /v1/users/me ──────────────────────────────────────────────────────────

/// Return the authenticated user's own profile.
/// Only fields the user is allowed to see about themselves are returned.
async fn get_me_handler(user: AuthUser) -> Json<serde_json::Value> {
    Json(json!({
        "id":           user.id,
        "email":        user.email,
        "display_name": user.display_name,
    }))
}

// ── PATCH /v1/users/me ────────────────────────────────────────────────────────

/// Update the authenticated user's own profile.
///
/// Allowlisted fields: `display_name` only.
/// Users may NOT change: email, role, status, auth_user_id, id.
async fn patch_me_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<UpdateUserProfileInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Validate input — rejects HTML, enforces length
    validate(&body)?;

    let display_name = body.display_name.as_deref();

    let row = sqlx::query!(
        r#"
        UPDATE users
        SET    display_name = COALESCE($2, display_name),
               updated_at   = NOW()
        WHERE  id = $1
          AND  status != 'deactivated'
        RETURNING id, email, display_name
        "#,
        user.id,
        display_name,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("user not found".into()))?;

    tracing::info!(
        user_id = %user.id,
        "user profile updated"
    );

    Ok(Json(json!({
        "id":           row.id,
        "email":        row.email,
        "display_name": row.display_name,
    })))
}
