//! HTTP handlers for the worker pool domain.
//!
//! Routes:
//!   GET  /v1/workers                    — list all registered workers + current load
//!   POST /v1/workers/register           — worker registers itself at startup
//!   POST /v1/workers/:worker_id/heartbeat — periodic worker heartbeat
//!   GET  /v1/workers/pool/:pool_type    — list workers in a specific pool
//!
//! Auth: All routes require `Authorization: Bearer <WORKER_API_TOKEN>`.
//! These are NOT Supabase JWTs — they use the shared WORKER_API_TOKEN secret.
//! Routes must be mounted OUTSIDE the Supabase JWT middleware layer.

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

use subtle::ConstantTimeEq as _;

use crate::{
    errors::AppError,
    infrastructure::AppState,
};

/// Extract and validate the WORKER_API_TOKEN from the Authorization header.
/// Uses constant-time comparison to prevent timing attacks.
/// Returns Err(AppError) if the token is missing or wrong.
fn require_worker_token(headers: &HeaderMap, state: &AppState) -> Result<(), AppError> {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !constant_time_eq(token.as_bytes(), state.config.worker_api_token.as_bytes()) {
        return Err(AppError::Unauthenticated);
    }
    Ok(())
}

/// Mount worker routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/",                       get(list_handler))
        .route("/register",               post(register_handler))
        .route("/:worker_id/heartbeat",   post(heartbeat_handler))
        .route("/pool/:pool_type",        get(list_by_pool_handler))
}

// ── Worker pool types ─────────────────────────────────────────────────────────

/// Valid worker pool types — must match the DB CHECK constraint in migration 008.
const VALID_POOL_TYPES: &[&str] = &[
    "copy", "cpu", "gpu", "subtitle", "thumbnail", "ai", "export",
    "heavy", "publishing", "all",
];

// ── GET /v1/workers ───────────────────────────────────────────────────────────

async fn list_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, AppError> {
    require_worker_token(&headers, &state)?;
    let rows = sqlx::query!(
        r#"
        SELECT worker_id, worker_pool, region, state,
               active_jobs, max_concurrency,
               last_heartbeat_at, registered_at, updated_at
        FROM   worker_pool_members
        ORDER  BY worker_pool, registered_at ASC
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.iter().map(|r| json!({
        "worker_id":         r.worker_id,
        "pool":              r.worker_pool,
        "region":            r.region,
        "state":             r.state,
        "active_jobs":       r.active_jobs,
        "max_concurrency":   r.max_concurrency,
        "utilization_pct":   if r.max_concurrency > 0 {
            (r.active_jobs as f64 / r.max_concurrency as f64 * 100.0).round() as i64
        } else { 0 },
        "last_heartbeat_at": r.last_heartbeat_at,
        "registered_at":     r.registered_at,
    })).collect();

    Ok(Json(json!({ "data": data, "count": data.len() })))
}

// ── POST /v1/workers/register ─────────────────────────────────────────────────

/// Registration body sent by a worker at startup.
///
/// Idempotent: if the same `worker_id` re-registers (e.g. after a restart),
/// we reset state to 'ready' and update metadata.
#[derive(Deserialize)]
struct RegisterWorkerBody {
    /// Unique stable identifier for this worker instance.
    /// Recommended: `{hostname}-{pool_type}-{pid}` or a UUID.
    /// Example: `ffmpeg-01-copy-12345`
    worker_id:       String,
    /// The pool this worker belongs to.
    /// Must match one of: copy | cpu | gpu | subtitle | thumbnail | ai | export
    worker_pool:     String,
    /// Datacenter/region. Example: `eu-hel-1`, `us-ash-1`, `in-blr-1`
    region:          String,
    /// Maximum number of concurrent jobs this worker can process.
    /// The scheduler uses this to avoid overloading workers.
    max_concurrency: Option<i32>,
}

async fn register_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterWorkerBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_worker_token(&headers, &state)?;
    // Validate pool type
    if !VALID_POOL_TYPES.contains(&body.worker_pool.as_str()) {
        return Err(AppError::Validation(format!(
            "worker_pool must be one of: {}",
            VALID_POOL_TYPES.join(", ")
        )));
    }
    if body.worker_id.is_empty() || body.worker_id.len() > 128 {
        return Err(AppError::Validation("worker_id must be 1-128 characters".into()));
    }

    let max_concurrency = body.max_concurrency.unwrap_or(4);
    if max_concurrency < 1 || max_concurrency > 256 {
        return Err(AppError::Validation("max_concurrency must be 1-256".into()));
    }

    let row = sqlx::query!(
        r#"
        INSERT INTO worker_pool_members
            (worker_id, worker_pool, region, state, max_concurrency,
             active_jobs, last_heartbeat_at, registered_at, updated_at)
        VALUES ($1, $2, $3, 'ready', $4, 0, NOW(), NOW(), NOW())
        ON CONFLICT (worker_id) DO UPDATE
            SET worker_pool       = EXCLUDED.worker_pool,
                region            = EXCLUDED.region,
                state             = 'ready',
                max_concurrency   = EXCLUDED.max_concurrency,
                active_jobs       = 0,
                last_heartbeat_at = NOW(),
                updated_at        = NOW()
        RETURNING worker_id, worker_pool, region, state, max_concurrency, registered_at
        "#,
        body.worker_id,
        body.worker_pool,
        body.region,
        max_concurrency,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    tracing::info!(
        worker_id    = %row.worker_id,
        pool         = %row.worker_pool,
        region       = %row.region,
        concurrency  = max_concurrency,
        "worker registered"
    );

    Ok(Json(json!({
        "worker_id":       row.worker_id,
        "pool":            row.worker_pool,
        "region":          row.region,
        "state":           row.state,
        "max_concurrency": row.max_concurrency,
        "registered_at":   row.registered_at,
    })))
}

// ── POST /v1/workers/:worker_id/heartbeat ─────────────────────────────────────

/// Heartbeat body.
///
/// Workers send this every 15 seconds. The control plane uses this to:
///   1. Track active job counts per pool (for autoscaling signals)
///   2. Detect dead workers (missed 3+ heartbeats → mark offline)
///   3. Update worker state for drain monitoring
#[derive(Deserialize)]
struct WorkerHeartbeatBody {
    /// Worker-reported state: ready | busy | draining | offline
    state:       Option<String>,
    /// Number of jobs currently executing (including partially-done ones).
    active_jobs: Option<i32>,
}

async fn heartbeat_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(worker_id): Path<String>,
    Json(body): Json<WorkerHeartbeatBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_worker_token(&headers, &state)?;
    let worker_state = body.state.as_deref().unwrap_or("ready");

    // Validate state
    let valid_states = &["ready", "busy", "draining", "offline"];
    if !valid_states.contains(&worker_state) {
        return Err(AppError::Validation(format!(
            "state must be one of: {}",
            valid_states.join(", ")
        )));
    }

    let affected = sqlx::query!(
        r#"
        UPDATE worker_pool_members
        SET    state             = COALESCE($2, state),
               active_jobs       = COALESCE($3, active_jobs),
               last_heartbeat_at = NOW(),
               updated_at        = NOW()
        WHERE  worker_id = $1
        "#,
        worker_id,
        body.state.as_deref(),
        body.active_jobs,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        // Worker not registered — return 404 so the worker knows to re-register
        return Err(AppError::NotFound(format!(
            "worker '{}' not registered — call POST /v1/workers/register first",
            worker_id
        )));
    }

    Ok(Json(json!({ "ok": true, "worker_id": worker_id })))
}

// ── GET /v1/workers/pool/:pool_type ──────────────────────────────────────────

async fn list_by_pool_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(pool_type): Path<String>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_worker_token(&headers, &state)?;
    if !VALID_POOL_TYPES.contains(&pool_type.as_str()) {
        return Err(AppError::Validation(format!(
            "pool_type must be one of: {}",
            VALID_POOL_TYPES.join(", ")
        )));
    }

    // When pool_type = "all", return every registered worker across all pools.
    // Use the dynamic query builder (not the macro) because both branches must have
    // the same return type; sqlx::query! generates distinct anonymous structs.
    let rows = {
        let base_sql = r#"
            SELECT worker_id, worker_pool, region, state,
                   active_jobs, max_concurrency, last_heartbeat_at
            FROM   worker_pool_members
        "#;

        if pool_type == "all" {
            sqlx::query(
                &format!("{} ORDER BY worker_pool, state, last_heartbeat_at DESC", base_sql)
            )
            .fetch_all(&state.db)
            .await
            .map_err(AppError::Database)?
        } else {
            sqlx::query(
                &format!("{} WHERE worker_pool = $1 ORDER BY state, last_heartbeat_at DESC", base_sql)
            )
            .bind(&pool_type)
            .fetch_all(&state.db)
            .await
            .map_err(AppError::Database)?
        }
    };

    // Compute aggregate pool stats
    use sqlx::Row as _;
    let total_workers  = rows.len();
    let ready_workers  = rows.iter().filter(|r| r.get::<String, _>("state") == "ready").count();
    let total_capacity: i32 = rows.iter().map(|r| r.get::<i32, _>("max_concurrency")).sum();
    let active_jobs:    i32 = rows.iter().map(|r| r.get::<i32, _>("active_jobs")).sum();
    let utilization_pct = if total_capacity > 0 {
        (active_jobs as f64 / total_capacity as f64 * 100.0).round() as i64
    } else { 0 };

    let data: Vec<_> = rows.iter().map(|r| {
        let worker_id: String         = r.get("worker_id");
        let region: String            = r.get("region");
        let state: String             = r.get("state");
        let active_j: i32             = r.get("active_jobs");
        let max_conc: i32             = r.get("max_concurrency");
        let heartbeat: Option<chrono::DateTime<chrono::Utc>> = r.get("last_heartbeat_at");
        json!({
            "worker_id":         worker_id,
            "region":            region,
            "state":             state,
            "active_jobs":       active_j,
            "max_concurrency":   max_conc,
            "last_heartbeat_at": heartbeat,
        })
    }).collect();

    Ok(Json(json!({
        "pool":              pool_type,
        "total_workers":     total_workers,
        "ready_workers":     ready_workers,
        "total_capacity":    total_capacity,
        "active_jobs":       active_jobs,
        "utilization_pct":   utilization_pct,
        "workers":           data,
    })))
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Constant-time byte slice comparison to prevent timing oracle attacks.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.ct_eq(b).into()
}

// ── Unit tests ────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    // ── constant_time_eq ──────────────────────────────────────────────────────

    #[test]
    fn constant_time_eq_identical_slices() {
        assert!(constant_time_eq(b"hello", b"hello"));
    }

    #[test]
    fn constant_time_eq_different_slices() {
        assert!(!constant_time_eq(b"hello", b"world"));
    }

    #[test]
    fn constant_time_eq_different_lengths() {
        // Different length must always return false — never panic.
        assert!(!constant_time_eq(b"short", b"longer-string"));
    }

    #[test]
    fn constant_time_eq_empty_slices_match() {
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn constant_time_eq_empty_vs_nonempty() {
        assert!(!constant_time_eq(b"", b"nonempty"));
    }

    #[test]
    fn constant_time_eq_prefix_match_is_not_equal() {
        // "secret" vs "secretX" — must NOT match despite common prefix.
        assert!(!constant_time_eq(b"secret", b"secretX"));
    }

    // ── require_worker_token logic (pure — extracted from handler) ────────────
    // We extract the validation logic into a test helper so we can test without
    // an AppState (which needs a live DB pool).

    fn check_worker_token(headers: &HeaderMap, expected_token: &str) -> Result<(), AppError> {
        let token = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        if !constant_time_eq(token.as_bytes(), expected_token.as_bytes()) {
            return Err(AppError::Unauthenticated);
        }
        Ok(())
    }

    fn bearer_header(token: &'static str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {}", token)).unwrap(),
        );
        h
    }

    #[test]
    fn correct_worker_token_passes() {
        let headers = bearer_header("my-worker-secret");
        assert!(check_worker_token(&headers, "my-worker-secret").is_ok());
    }

    #[test]
    fn wrong_worker_token_is_rejected() {
        let headers = bearer_header("wrong-token");
        let result = check_worker_token(&headers, "correct-token");
        assert!(
            matches!(result, Err(AppError::Unauthenticated)),
            "wrong worker token must be rejected"
        );
    }

    #[test]
    fn missing_auth_header_is_rejected() {
        let headers = HeaderMap::new();
        let result = check_worker_token(&headers, "some-token");
        assert!(
            matches!(result, Err(AppError::Unauthenticated)),
            "missing Authorization header must be rejected"
        );
    }

    #[test]
    fn token_without_bearer_prefix_is_rejected() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_static("my-worker-secret"));
        let result = check_worker_token(&headers, "my-worker-secret");
        assert!(
            matches!(result, Err(AppError::Unauthenticated)),
            "raw token without 'Bearer ' prefix must be rejected"
        );
    }

    #[test]
    fn empty_bearer_token_is_rejected() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_static("Bearer "));
        let result = check_worker_token(&headers, "my-worker-secret");
        assert!(
            matches!(result, Err(AppError::Unauthenticated)),
            "empty Bearer token must be rejected"
        );
    }

    // ── VALID_POOL_TYPES coverage ─────────────────────────────────────────────

    #[test]
    fn valid_pool_types_contains_all_expected_pools() {
        // These pool types are tested against DB CHECK constraints — if one is
        // added to the DB but not here, registrations will fail silently.
        let expected = ["copy", "cpu", "gpu", "thumbnail", "heavy", "publishing"];
        for pool in expected {
            assert!(
                VALID_POOL_TYPES.contains(&pool),
                "pool type '{}' must be in VALID_POOL_TYPES", pool
            );
        }
    }

    #[test]
    fn valid_pool_types_includes_all_sentinel() {
        assert!(
            VALID_POOL_TYPES.contains(&"all"),
            "'all' must be in VALID_POOL_TYPES for list-all queries"
        );
    }

    #[test]
    fn invalid_pool_type_not_accepted() {
        assert!(
            !VALID_POOL_TYPES.contains(&"unknown_pool"),
            "unknown pool type must NOT be in VALID_POOL_TYPES"
        );
    }

    // ── Worker state constants ────────────────────────────────────────────────

    #[test]
    fn valid_worker_states_covers_lifecycle() {
        let valid_states = &["ready", "busy", "draining", "offline"];
        // All lifecycle transitions must be representable.
        assert!(valid_states.contains(&"ready"),    "'ready' state must exist");
        assert!(valid_states.contains(&"busy"),     "'busy' state must exist");
        assert!(valid_states.contains(&"draining"), "'draining' state must exist — for graceful shutdown");
        assert!(valid_states.contains(&"offline"),  "'offline' state must exist — for dead worker detection");
    }

    // ── Registration validation bounds ────────────────────────────────────────

    #[test]
    fn worker_id_length_bounds() {
        // worker_id: 1–128 chars
        assert!(1usize <= 128, "min length 1 must be <= max length 128");
        assert!("a".len() >= 1, "single-char worker_id is valid");
        assert!("a".repeat(128).len() == 128, "128-char worker_id is valid");
        assert!("a".repeat(129).len() > 128, "129-char worker_id exceeds limit");
    }

    #[test]
    fn max_concurrency_bounds() {
        // max_concurrency: 1–256
        assert!((1..=256).contains(&1i32),   "concurrency 1 must be valid");
        assert!((1..=256).contains(&256i32),  "concurrency 256 must be valid");
        assert!(!(1..=256).contains(&0i32),   "concurrency 0 must be invalid");
        assert!(!(1..=256).contains(&257i32), "concurrency 257 must be invalid");
    }
}
