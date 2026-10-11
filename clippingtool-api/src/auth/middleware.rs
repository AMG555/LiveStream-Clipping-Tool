//! Supabase Auth JWT validation middleware.
//!
//! Supabase Auth issues RS256 JWTs with a JWKS endpoint at:
//!   `https://<project>.supabase.co/auth/v1/.well-known/jwks.json`
//!
//! The existing `JwksCache` infrastructure is used unchanged — only the
//! claims struct is different from the Clerk version.
//!
//! # Supabase JWT claim differences from Clerk
//!
//! | Claim      | Supabase Auth      | Clerk (removed)       |
//! |------------|--------------------|-----------------------|
//! | `sub`      | UUID string        | `user_2abc...` string |
//! | `aud`      | `"authenticated"`  | custom audience       |
//! | `role`     | `"authenticated"`  | absent                |
//! | `email`    | user's email       | present (if configured)|
//! | `org_id`   | absent             | Clerk org context     |
//! | `org_role` | absent             | Clerk org role        |
//!
//! Organization membership and RBAC are handled by the `memberships` table —
//! they are NOT encoded in the JWT. This is correct: JWTs should not carry
//! mutable authorization state that can become stale.
//!
//! # Hot path performance
//! - Decode JWT header → look up kid in DashMap cache (O(1), no lock)
//! - Verify RS256 signature locally (no Supabase API call)
//! - JIT upsert user in PostgreSQL via `auth_user_id` (single indexed query)
//! - Zero external calls on the hot path (same as the Clerk implementation)

use axum::{
    extract::{Request, State},
    http::header::AUTHORIZATION,
    middleware::Next,
    response::IntoResponse,
};
use jsonwebtoken::{decode, decode_header, Validation};
use serde::{Deserialize, Serialize};
use tracing::{debug, instrument, warn};
use uuid::Uuid;

use crate::{
    auth::repository::AuthRepository,
    errors::AppError,
    infrastructure::AppState,
};

// ── Supabase Auth JWT claims ──────────────────────────────────────────────────

/// Claims extracted from a Supabase Auth RS256 JWT.
///
/// Supabase Auth always includes `sub` (UUID), `aud` ("authenticated"),
/// `role` ("authenticated"), and `exp`/`iat`.
/// `email` is included when the user has an email address.
/// `app_metadata` and `user_metadata` may carry additional claims.
#[derive(Debug, Deserialize)]
pub struct SupabaseClaims {
    /// Subject — Supabase Auth user UUID (matches `auth.users.id`).
    /// This is what we store in `users.auth_user_id`.
    pub sub: String,
    /// Token expiry (Unix timestamp).
    pub exp: u64,
    /// Token issued-at (Unix timestamp).
    pub iat: u64,
    /// Audience — always `"authenticated"` for Supabase Auth.
    /// We validate this to reject tokens issued for other purposes.
    #[serde(default)]
    pub aud: Option<serde_json::Value>,
    /// Role — always `"authenticated"` for regular user JWTs.
    /// Service role JWTs have `"service_role"` — we reject those here.
    #[serde(default)]
    pub role: Option<String>,
    /// User's email address.
    #[serde(default)]
    pub email: Option<String>,
    /// App metadata (admin-controlled, not user-settable).
    /// Can carry custom fields set via Supabase Auth admin API.
    #[serde(default)]
    pub app_metadata: Option<serde_json::Value>,
    /// User metadata (user-controllable via client SDK).
    /// We read `full_name`/`display_name` from here for display purposes only.
    #[serde(default)]
    pub user_metadata: Option<serde_json::Value>,
}

impl SupabaseClaims {
    /// Extract display name from user_metadata, if available.
    pub fn display_name(&self) -> Option<String> {
        let meta = self.user_metadata.as_ref()?;
        meta.get("full_name")
            .or_else(|| meta.get("name"))
            .or_else(|| meta.get("display_name"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    }
}

// ── Authenticated user injected into request extensions ───────────────────────

/// Represents the authenticated user on a request.
/// Injected by the auth middleware; extracted by handlers via `FromRequestParts`.
///
/// The same `AuthUser` struct is used regardless of auth provider.
/// Only `auth_user_id` is provider-specific (Supabase Auth UUID vs Clerk string).
#[derive(Debug, Clone, Serialize)]
pub struct AuthUser {
    /// Internal ClippingTool user UUID (from `users` table).
    pub id: Uuid,
    /// Supabase Auth user UUID string (sub claim).
    /// Stored as `users.auth_user_id`.
    pub auth_user_id: String,
    /// User's email address.
    pub email: String,
    /// Display name, if set in user_metadata.
    pub display_name: Option<String>,
}

// ── Axum extractor ────────────────────────────────────────────────────────────

/// Axum `FromRequestParts` extractor that pulls `AuthUser` from request extensions.
///
/// Use in any handler that requires authentication:
/// ```ignore
/// async fn my_handler(user: AuthUser) -> impl IntoResponse { ... }
/// ```
#[axum::async_trait]
impl<S> axum::extract::FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
{
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<AuthUser>()
            .cloned()
            .ok_or(AppError::Unauthenticated)
    }
}

// ── Middleware ────────────────────────────────────────────────────────────────

/// Axum middleware that validates the Supabase Auth JWT and injects `AuthUser`.
///
/// Install on protected route groups only — public routes (health, webhooks)
/// must not be wrapped with this middleware.
///
/// # Security decisions
/// - RS256 signature is validated locally against the JWKS cache.
/// - `service_role` JWTs are rejected — they bypass RLS and must never be
///   used by end-user clients.
/// - Audience is validated against `SUPABASE_AUTH_AUDIENCE` (default: `"authenticated"`).
#[instrument(skip_all, name = "supabase_auth")]
pub async fn auth_middleware(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Result<impl IntoResponse, AppError> {
    // ── Dev bypass ───────────────────────────────────────────────────────────
    // Only activate when AUTH_DEV_BYPASS=true AND there is no real Bearer token.
    // If a real Supabase JWT is present, validate it normally — this allows the
    // production frontend (clippingtool-web.pages.dev) to work against the local
    // API without the dev user overriding real accounts or breaking admin redirects.
    let has_real_token = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.starts_with("Bearer "))
        .unwrap_or(false);

    if state.config.clerk_dev_bypass && !has_real_token {
        let dev_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM users WHERE email = 'test@local.dev' LIMIT 1"
        )
        .fetch_optional(state.superuser_db.pool())
        .await
        .ok()
        .flatten();

        let dev_user = AuthUser {
            id:            dev_id.unwrap_or_else(Uuid::nil),
            auth_user_id:  "dev-user-1".to_string(),
            email:         "test@local.dev".to_string(),
            display_name:  Some("Test User".to_string()),
        };
        request.extensions_mut().insert(dev_user);
        return Ok(next.run(request).await);
    }

    // ── Extract Bearer token ──────────────────────────────────────────────────
    let token = extract_bearer_token(&request)?;

    // ── Decode JWT header to get kid ─────────────────────────────────────────
    let header = decode_header(token).map_err(|e| {
        debug!(error = %e, "invalid JWT header");
        AppError::Unauthenticated
    })?;

    let kid = header.kid.as_deref().unwrap_or("default");

    // ── Look up key from JWKS cache ───────────────────────────────────────────
    let cached_key = match state.jwks_cache.get(kid) {
        Some(k) => k,
        None => {
            // Unknown kid — attempt JWKS refresh (rate-limited to 30s cooldown)
            state.jwks_cache.try_refresh().await.map_err(|e| {
                warn!(error = %e, "JWKS refresh failed");
                AppError::Unauthenticated
            })?;

            state.jwks_cache.get(kid).ok_or_else(|| {
                warn!(kid = %kid, "JWT kid not found even after JWKS refresh");
                AppError::Unauthenticated
            })?
        }
    };

    // ── Validate JWT signature and claims ────────────────────────────────────
    let mut validation = Validation::new(cached_key.algorithm);
    // Supabase Auth audience is "authenticated" by default.
    // Override with SUPABASE_AUTH_AUDIENCE env var if customized.
    validation.set_audience(&[&state.config.clerk_audience]);
    // 60s leeway for minor clock skew
    validation.leeway = 60;

    let token_data = decode::<SupabaseClaims>(token, &cached_key.decoding_key, &validation)
        .map_err(|e| {
            debug!(error = %e, "JWT validation failed");
            AppError::Unauthenticated
        })?;

    let claims = token_data.claims;

    // ── Reject service_role JWTs ─────────────────────────────────────────────
    // Service role tokens bypass RLS and should NEVER be used by end users.
    // If we see one in an end-user request, reject immediately.
    if claims.role.as_deref() == Some("service_role") {
        warn!("service_role JWT rejected in user-facing endpoint");
        return Err(AppError::Unauthenticated);
    }

    // ── Load or JIT-create user in PostgreSQL ─────────────────────────────────
    // Uses the superuser pool for the upsert:
    // - RLS context (app.current_user_id) is not yet set — chicken-and-egg
    // - We need the user's UUID to set the RLS context
    // - Superuser pool bypasses RLS for this single bootstrap query ONLY
    // - All subsequent handler queries use the app pool (subject to RLS)
    let is_platform_admin = claims
        .email
        .as_deref()
        .map(|e| state.config.is_platform_admin(e))
        .unwrap_or(false);

    let repo  = AuthRepository::new(state.superuser_db.pool().clone());
    let user  = repo
        .authenticate_from_claims(&claims, is_platform_admin)
        .await?;

    // ── Inject into request extensions ───────────────────────────────────────
    request.extensions_mut().insert(user);

    Ok(next.run(request).await)
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn extract_bearer_token(request: &Request) -> Result<&str, AppError> {
    let header = request
        .headers()
        .get(AUTHORIZATION)
        .ok_or(AppError::Unauthenticated)?
        .to_str()
        .map_err(|_| AppError::Unauthenticated)?;

    header
        .strip_prefix("Bearer ")
        .ok_or(AppError::Unauthenticated)
}
