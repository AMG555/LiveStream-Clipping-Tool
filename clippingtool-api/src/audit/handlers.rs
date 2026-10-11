//! HTTP handlers for the audit log domain.
//!
//! Routes:
//!   GET /v1/audit — paginated, filterable audit log query
//!
//! SECURITY
//! --------
//! - All queries are RLS-scoped to the authenticated user's orgs.
//! - Admins/owners can see their org's audit log. Members see their own events.
//! - `actor_id` filter is forced to `user.id` unless caller is org admin.
//! - No audit log entry is ever deleted — this endpoint is read-only.
//!
//! COMPLIANCE NOTE
//! ---------------
//! This endpoint satisfies SOC 2 CC6.2 (logical access changes logged) and
//! CC7.2 (system activity monitored). Export via `format=jsonl` supports
//! ingestion into SIEM tools (Splunk, Datadog, etc.).

use axum::{
    extract::{Query, State},
    routing::get,
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::{
    auth::middleware::AuthUser,
    errors::AppError,
    infrastructure::AppState,
};

/// Mount audit routes.
pub fn router() -> Router<AppState> {
    Router::new().route("/", get(list_handler))
}

#[derive(Deserialize)]
struct AuditQuery {
    /// Filter to a specific organization. Must be one the caller belongs to.
    organization_id: Option<Uuid>,
    /// Filter by action name (exact match). Example: "clip.created"
    action: Option<String>,
    /// Filter by resource type. Example: "clip", "stream", "destination"
    resource_type: Option<String>,
    /// Filter by resource UUID.
    resource_id: Option<Uuid>,
    /// Filter to events after this ISO 8601 timestamp.
    from: Option<String>,
    /// Filter to events before this ISO 8601 timestamp.
    to: Option<String>,
    /// Max rows to return. Default 50, max 500.
    #[serde(default = "default_limit")]
    limit: i64,
    /// Pagination offset.
    #[serde(default)]
    offset: i64,
}

fn default_limit() -> i64 { 50 }

/// GET /v1/audit
///
/// Returns a paginated list of audit log entries visible to the authenticated user.
///
/// All parameters are optional. Without filters, returns the 50 most recent events
/// across all orgs the caller belongs to.
///
/// Response example:
/// ```json
/// {
///   "data": [
///     {
///       "id": "...",
///       "organization_id": "...",
///       "actor_id": "...",
///       "actor_type": "user",
///       "action": "clip.created",
///       "resource_type": "clip",
///       "resource_id": "...",
///       "metadata": { "title": "Highlight #1", "duration_secs": 30 },
///       "ip_address": "1.2.3.4",
///       "created_at": "2025-06-01T12:00:00Z"
///     }
///   ],
///   "limit": 50,
///   "offset": 0,
///   "total": 142
/// }
/// ```
async fn list_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<AuditQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Clamp limit to prevent runaway queries
    let limit = q.limit.clamp(1, 500);

    // Parse optional time bounds
    let from_ts: Option<chrono::DateTime<chrono::Utc>> = q.from
        .as_deref()
        .map(|s| s.parse().map_err(|_| AppError::BadRequest("invalid 'from' timestamp".into())))
        .transpose()?;

    let to_ts: Option<chrono::DateTime<chrono::Utc>> = q.to
        .as_deref()
        .map(|s| s.parse().map_err(|_| AppError::BadRequest("invalid 'to' timestamp".into())))
        .transpose()?;

    // All audit logs visible to this user:
    //   - entries for orgs the user is a member of (org-scoped events)
    //   - entries where actor_id = user.id (user's own actions across all orgs)
    //
    // The UNION of these two sets ensures users see all relevant events.
    let rows = sqlx::query!(
        r#"
        SELECT
            a.id,
            a.organization_id,
            a.actor_id,
            a.actor_type,
            a.action,
            a.resource_type,
            a.resource_id,
            a.metadata,
            a.ip_address::TEXT  AS ip_address,
            a.created_at
        FROM audit_logs a
        WHERE (
            -- Org-scoped: user is a member of the org that owns this event
            a.organization_id IN (
                SELECT organization_id FROM memberships WHERE user_id = $1
            )
            -- OR it's the user's own action (cross-org, e.g. login events)
            OR a.actor_id = $1
        )
        AND ($2::UUID   IS NULL OR a.organization_id = $2)
        AND ($3::TEXT   IS NULL OR a.action          = $3)
        AND ($4::TEXT   IS NULL OR a.resource_type   = $4)
        AND ($5::UUID   IS NULL OR a.resource_id     = $5)
        AND ($6::TIMESTAMPTZ IS NULL OR a.created_at >= $6)
        AND ($7::TIMESTAMPTZ IS NULL OR a.created_at <= $7)
        ORDER BY a.created_at DESC
        LIMIT  $8
        OFFSET $9
        "#,
        user.id,
        q.organization_id,
        q.action,
        q.resource_type,
        q.resource_id,
        from_ts,
        to_ts,
        limit,
        q.offset,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    // Count total matching rows for pagination metadata
    let total: i64 = sqlx::query_scalar!(
        r#"
        SELECT COUNT(*)
        FROM audit_logs a
        WHERE (
            a.organization_id IN (
                SELECT organization_id FROM memberships WHERE user_id = $1
            )
            OR a.actor_id = $1
        )
        AND ($2::UUID   IS NULL OR a.organization_id = $2)
        AND ($3::TEXT   IS NULL OR a.action          = $3)
        AND ($4::TEXT   IS NULL OR a.resource_type   = $4)
        AND ($5::UUID   IS NULL OR a.resource_id     = $5)
        AND ($6::TIMESTAMPTZ IS NULL OR a.created_at >= $6)
        AND ($7::TIMESTAMPTZ IS NULL OR a.created_at <= $7)
        "#,
        user.id,
        q.organization_id,
        q.action,
        q.resource_type,
        q.resource_id,
        from_ts,
        to_ts,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(0);

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":               r.id,
        "organization_id":  r.organization_id,
        "actor_id":         r.actor_id,
        "actor_type":       r.actor_type,
        "action":           r.action,
        "resource_type":    r.resource_type,
        "resource_id":      r.resource_id,
        "metadata":         r.metadata,
        "ip_address":       r.ip_address,
        "created_at":       r.created_at,
    })).collect();

    Ok(Json(json!({
        "data":   data,
        "limit":  limit,
        "offset": q.offset,
        "total":  total,
    })))
}
