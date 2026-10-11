//! Redis sliding-window rate limiting middleware.
//!
//! Rate limits are enforced per `(user_id, endpoint_class)`.
//! Each class has its own bucket with configurable capacity and refill rate.
//!
//! ## Endpoint classes
//! | Class           | Limit       | Use case                              |
//! |-----------------|-------------|---------------------------------------|
//! | `api_general`   | 300 / min   | All standard API calls                |
//! | `upload`        | 10 / min    | Asset upload-URL generation           |
//! | `export`        | 20 / min    | Clip export / publishing jobs         |
//!
//! ## Algorithm
//! Sliding-window counter implemented with a single Redis `INCR` + `EXPIRE` per request.
//! Correct for burst protection at this scale. Fails open on Redis error.
//!
//! Key format: `rate_limit:{user_id}:{endpoint_class}:{window_start_unix_minute}`
//!
//! ## Headers
//! - `X-RateLimit-Limit`: configured maximum for this window
//! - `X-RateLimit-Remaining`: requests left in the current window
//! - `Retry-After`: seconds until next window (only on 429)

use axum::{
    body::Body,
    extract::State,
    http::{HeaderValue, Request, Response, StatusCode},
    middleware::Next,
    response::IntoResponse,
    Json,
};
use redis::AsyncCommands;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use crate::{auth::middleware::AuthUser, infrastructure::AppState};

/// Endpoint class — used to select the rate limit bucket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointClass {
    /// Standard API calls (300/min per org).
    ApiGeneral,
    /// Asset upload-URL generation (10/min per org).
    Upload,
    /// Clip export / publishing (20/min per org).
    Export,
}

impl EndpointClass {
    /// Maximum requests per minute for this class.
    pub fn limit_per_minute(self) -> u64 {
        match self {
            EndpointClass::ApiGeneral => 300,
            EndpointClass::Upload => 10,
            EndpointClass::Export => 20,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            EndpointClass::ApiGeneral => "api_general",
            EndpointClass::Upload => "upload",
            EndpointClass::Export => "export",
        }
    }
}

/// Result of a rate limit check.
#[derive(Debug)]
pub struct RateLimitResult {
    pub allowed: bool,
    pub limit: u64,
    pub remaining: u64,
    /// Seconds until the current window expires.
    pub retry_after_secs: u64,
}

/// Check the rate limit for a given organization and endpoint class.
///
/// Increments the sliding-window counter in Redis. Returns `allowed = false`
/// if the counter exceeds the limit. On Redis failure, defaults to ALLOW
/// (fail-open) and logs a warning — rate limiting must not break the API.
pub async fn check_rate_limit(
    redis: &redis::Client,
    org_id: Uuid,
    class: EndpointClass,
) -> RateLimitResult {
    let limit = class.limit_per_minute();

    // Current minute bucket (UTC)
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let window = now_secs / 60; // window key changes every minute
    let window_remaining_secs = 60 - (now_secs % 60);

    let key = format!("rate_limit:{}:{}:{}", org_id, class.as_str(), window);

    match redis.get_async_connection().await {
        Err(e) => {
            tracing::warn!(
                error = %e,
                org_id = %org_id,
                class = class.as_str(),
                "Redis connection failed for rate limit check — failing open"
            );
            RateLimitResult {
                allowed: true,
                limit,
                remaining: limit,
                retry_after_secs: window_remaining_secs,
            }
        }
        Ok(mut conn) => {
            // INCR is atomic; EXPIRE is set only on first request in the window.
            let count: u64 = match conn.incr::<_, _, u64>(&key, 1u64).await {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        key = %key,
                        "Redis INCR failed for rate limit — failing open"
                    );
                    return RateLimitResult {
                        allowed: true,
                        limit,
                        remaining: limit,
                        retry_after_secs: window_remaining_secs,
                    };
                }
            };

            // Set expiry on first request so the key auto-cleans after the window.
            if count == 1 {
                if let Err(e) = conn.expire::<_, ()>(&key, 65i64).await {
                    tracing::warn!(error = %e, key = %key, "Redis EXPIRE failed for rate limit key");
                }
            }

            let allowed = count <= limit;
            let remaining = if allowed { limit.saturating_sub(count) } else { 0 };

            RateLimitResult {
                allowed,
                limit,
                remaining,
                retry_after_secs: window_remaining_secs,
            }
        }
    }
}

/// Build a 429 Too Many Requests response with `Retry-After` header.
fn rate_limit_exceeded_response(retry_after_secs: u64, limit: u64) -> Response<Body> {
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        Json(serde_json::json!({
            "error": {
                "code": "RATE_LIMIT_EXCEEDED",
                "message": "too many requests — please slow down"
            }
        })),
    )
        .into_response();

    let headers = response.headers_mut();
    headers.insert(
        "retry-after",
        HeaderValue::from_str(&retry_after_secs.to_string())
            .expect("numeric string is a valid header value"),
    );
    headers.insert(
        "x-ratelimit-limit",
        HeaderValue::from_str(&limit.to_string())
            .expect("numeric string is a valid header value"),
    );
    headers.insert(
        "x-ratelimit-remaining",
        HeaderValue::from_static("0"),
    );

    response
}

// ── Per-class middleware functions ────────────────────────────────────────────
// Each function is a standalone Axum middleware that can be applied to a
// specific route group.

/// Rate limit middleware for general API endpoints (300 req/min per org).
pub async fn rate_limit_api_general(
    State(state): State<AppState>,
    user: Option<AuthUser>,
    req: Request<Body>,
    next: Next,
) -> Response<Body> {
    apply_rate_limit(state, user, req, next, EndpointClass::ApiGeneral).await
}

/// Rate limit middleware for upload endpoints (10 req/min per org).
pub async fn rate_limit_upload(
    State(state): State<AppState>,
    user: Option<AuthUser>,
    req: Request<Body>,
    next: Next,
) -> Response<Body> {
    apply_rate_limit(state, user, req, next, EndpointClass::Upload).await
}

/// Rate limit middleware for export/publishing endpoints (20 req/min per org).
pub async fn rate_limit_export(
    State(state): State<AppState>,
    user: Option<AuthUser>,
    req: Request<Body>,
    next: Next,
) -> Response<Body> {
    apply_rate_limit(state, user, req, next, EndpointClass::Export).await
}

async fn apply_rate_limit(
    state: AppState,
    user: Option<AuthUser>,
    req: Request<Body>,
    next: Next,
    class: EndpointClass,
) -> Response<Body> {
    // If no authenticated user is present (public route), skip rate limiting.
    // Auth middleware will reject unauthenticated calls before they reach the handler.
    //
    // NOTE: The bucket key is the user's internal UUID, not an org UUID.
    // This enforces the limit per authenticated identity regardless of which
    // organization they are acting on. A single user cannot exceed the limit
    // across any combination of org contexts. This is intentional — users are
    // the attack surface for credential abuse, not organizations.
    let user_id = match user {
        Some(ref u) => u.id,
        None => return next.run(req).await,
    };

    let result = check_rate_limit(&state.redis, user_id, class).await;

    if !result.allowed {
        tracing::warn!(
            user_id = %user_id,
            class = class.as_str(),
            limit = result.limit,
            "rate limit exceeded"
        );
        return rate_limit_exceeded_response(result.retry_after_secs, result.limit);
    }

    // Attach informational headers to successful responses.
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&result.limit.to_string()) {
        headers.insert("x-ratelimit-limit", v);
    }
    if let Ok(v) = HeaderValue::from_str(&result.remaining.to_string()) {
        headers.insert("x-ratelimit-remaining", v);
    }

    response
}
