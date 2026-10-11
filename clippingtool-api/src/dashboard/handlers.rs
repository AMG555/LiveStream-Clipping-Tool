//! Dashboard stats endpoint.
//!
//! Routes:
//!   GET /v1/dashboard/stats   — live counts for the studio header bar
//!
//! Returns:
//! ```json
//! {
//!   "live_channels":   2,
//!   "clips_today":     14,
//!   "storage_used_gb": 3.7,
//!   "jobs_pending":    1
//! }
//! ```
//!
//! All counts are scoped to the authenticated user's memberships.
//! `organization_id` is optional — omit to aggregate across all user orgs.

use axum::{extract::{Query, State}, routing::get, Json, Router};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::{auth::middleware::AuthUser, errors::AppError, infrastructure::AppState};

pub fn router() -> Router<AppState> {
    Router::new().route("/stats", get(stats_handler))
}

#[derive(Deserialize)]
struct StatsQuery {
    organization_id: Option<Uuid>,
}

/// GET /v1/dashboard/stats
///
/// Returns aggregated stats visible to the current user, optionally filtered
/// by a specific org. When `organization_id` is omitted, stats span all orgs
/// the user is a member of.
async fn stats_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<StatsQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    // live_channels: streams currently in 'live' actual_state, in user's orgs
    let live_channels: i64 = sqlx::query_scalar!(
        r#"
        SELECT COUNT(*)
        FROM   streams s
        JOIN   memberships m ON m.organization_id = s.organization_id
        WHERE  m.user_id     = $1
          AND  ($2::uuid IS NULL OR s.organization_id = $2)
          AND  s.actual_state = 'live'
          AND  s.deleted_at IS NULL
        "#,
        user.id,
        q.organization_id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(0);

    // clips_today: clips created in the past 24 hours for user's orgs
    let clips_today: i64 = sqlx::query_scalar!(
        r#"
        SELECT COUNT(*)
        FROM   clips c
        JOIN   memberships m ON m.organization_id = c.organization_id
        WHERE  m.user_id     = $1
          AND  ($2::uuid IS NULL OR c.organization_id = $2)
          AND  c.created_at >= NOW() - INTERVAL '24 hours'
          AND  c.deleted_at IS NULL
        "#,
        user.id,
        q.organization_id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(0);

    // jobs_pending: enqueued or running processing jobs for user's orgs
    let jobs_pending: i64 = sqlx::query_scalar!(
        r#"
        SELECT COUNT(*)
        FROM   processing_jobs pj
        JOIN   memberships m ON m.organization_id = pj.organization_id
        WHERE  m.user_id   = $1
          AND  ($2::uuid IS NULL OR pj.organization_id = $2)
          AND  pj.status IN ('pending', 'running')
        "#,
        user.id,
        q.organization_id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(0);

    // storage_used_gb: sum of actual R2 object sizes from clips.storage_bytes.
    // Clips without storage_bytes (pre-migration or in-flight) fall back to
    // a ~100 MB estimate per clip so the total is never zero for ready clips.
    let storage_row = sqlx::query!(
        r#"
        SELECT
            COALESCE(SUM(CASE WHEN c.storage_bytes IS NOT NULL THEN c.storage_bytes ELSE 0 END), 0)::BIGINT    AS "tracked_bytes!: i64",
            COUNT(CASE WHEN c.storage_bytes IS NULL  THEN 1 END)                                                AS untracked_clips
        FROM   clips c
        JOIN   memberships m ON m.organization_id = c.organization_id
        WHERE  m.user_id     = $1
          AND  ($2::uuid IS NULL OR c.organization_id = $2)
          AND  c.status      = 'ready'
          AND  c.deleted_at  IS NULL
        "#,
        user.id,
        q.organization_id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    // Combine tracked bytes with estimate for untracked (pre-migration) clips
    let tracked_gb   = (storage_row.tracked_bytes as f64) / 1_073_741_824.0;
    let estimated_gb = (storage_row.untracked_clips.unwrap_or(0) as f64) * 0.1;
    let storage_used_gb = tracked_gb + estimated_gb;

    Ok(Json(json!({
        "live_channels":    live_channels,
        "clips_today":      clips_today,
        "storage_used_gb":  (storage_used_gb * 10.0).round() / 10.0,
        "jobs_pending":     jobs_pending,
    })))
}
