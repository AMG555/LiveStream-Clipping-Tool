//! HTTP handlers for the jobs domain.
//!
//! Routes:
//!   GET /v1/jobs?organization_id=… — list processing jobs for org
//!   GET /v1/jobs/:id               — get job status (for SSE poll fallback)

use axum::{
    extract::{Path, Query, State},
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

/// Mount jobs routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/",    get(list_handler))
        .route("/:id", get(get_handler))
}

#[derive(Deserialize)]
struct ListQuery {
    organization_id: Uuid,
    status: Option<String>,
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
}

fn default_limit() -> i64 { 50 }

// ── GET /v1/jobs?organization_id=… ───────────────────────────────────────────

async fn list_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    let is_member = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM memberships WHERE user_id=$1 AND organization_id=$2)",
        user.id, q.organization_id
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(false);

    if !is_member {
        return Err(AppError::Forbidden);
    }

    let rows = sqlx::query!(
        r#"
        SELECT id, job_type, status, payload, result,
               error_message, attempts, worker_id,
               created_at, started_at, completed_at
        FROM   processing_jobs
        WHERE  organization_id = $1
          AND  ($4::text IS NULL OR status = $4)
        ORDER  BY created_at DESC
        LIMIT  $2 OFFSET $3
        "#,
        q.organization_id,
        q.limit,
        q.offset,
        q.status.as_deref(),
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":            r.id,
        "job_type":      r.job_type,
        "status":        r.status,
        "error_message": r.error_message,
        "attempts":      r.attempts,
        "worker_id":     r.worker_id,
        "created_at":    r.created_at,
        "started_at":    r.started_at,
        "completed_at":  r.completed_at,
        // payload/result omitted from list — use GET /:id for full detail
    })).collect();

    Ok(Json(json!({ "data": data, "limit": q.limit, "offset": q.offset })))
}

// ── GET /v1/jobs/:id ──────────────────────────────────────────────────────────

async fn get_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT pj.id, pj.job_type, pj.status, pj.payload, pj.result,
               pj.error_message, pj.attempts, pj.worker_id,
               pj.created_at, pj.started_at, pj.completed_at
        FROM   processing_jobs pj
        JOIN   memberships m ON m.organization_id = pj.organization_id
        WHERE  pj.id = $1
          AND  m.user_id = $2
        "#,
        id,
        user.id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("job not found".into()))?;

    Ok(Json(json!({
        "id":            row.id,
        "job_type":      row.job_type,
        "status":        row.status,
        "payload":       row.payload,
        "result":        row.result,
        "error_message": row.error_message,
        "attempts":      row.attempts,
        "worker_id":     row.worker_id,
        "created_at":    row.created_at,
        "started_at":    row.started_at,
        "completed_at":  row.completed_at,
    })))
}
