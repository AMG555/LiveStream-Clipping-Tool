//! Legacy Clerk webhook endpoint — superseded by Supabase Auth Postgres trigger.
//!
//! # Migration note
//!
//! User lifecycle sync (user.created / user.updated / user.deleted) is now handled
//! entirely by the Postgres trigger installed in migration 011:
//!
//!   `handle_supabase_auth_user_created()` on `auth.users` INSERT
//!   `handle_supabase_auth_user_updated()` on `auth.users` UPDATE
//!
//! These triggers fire inside Supabase's Auth service and write directly to the
//! `public.users` table. No HTTP webhook is required.
//!
//! This module is kept as a tombstone so that any misconfigured client that still
//! POSTs to `/v1/webhooks/clerk` receives a clear `410 Gone` response with an
//! explanatory body rather than a 404 or silent hang.
//!
//! Route: POST /v1/webhooks/clerk  (public — no auth middleware)
//! Safe to remove this entire module once all legacy Clerk webhook configurations
//! have been decommissioned.

use axum::{http::StatusCode, response::IntoResponse, Json};
use serde_json::json;
use tracing::warn;

/// POST /v1/webhooks/clerk
///
/// Returns **410 Gone** — this endpoint is no longer operational.
///
/// User lifecycle events are now handled by Postgres trigger
/// `handle_supabase_auth_user_created` (migration 011).
pub async fn handle_clerk_webhook() -> impl IntoResponse {
    warn!("Request to deprecated /v1/webhooks/clerk endpoint — user sync is now Postgres-trigger-driven");

    (
        StatusCode::GONE,
        Json(json!({
            "error": {
                "code":    "ENDPOINT_DEPRECATED",
                "message": "This webhook endpoint has been superseded by a Postgres trigger. \
                            See migration 011 and ADR-016."
            }
        })),
    )
}
