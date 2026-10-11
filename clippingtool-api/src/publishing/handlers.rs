//! HTTP handlers for the publishing domain.
//!
//! Routes (user-facing, require Supabase Auth JWT):
//!   GET  /v1/publishing?organization_id=… — list publishing jobs for org
//!   POST /v1/publishing                   — create a publishing job (async)
//!   GET  /v1/publishing/:id               — get job status
//!
//! Routes (internal, require WORKER_API_TOKEN bearer auth):
//!   GET   /v1/internal/publishing/:id/exec-context — worker fetches clip URL + destination credentials
//!   PATCH /v1/internal/publishing/:id              — worker reports status update (running/completed/failed)
//!
//! ## Publishing queue
//!
//! When a publishing job is created (POST /v1/publishing), the handler also
//! enqueues a `publishing` job in Redis (`ct:queue:publishing`). The worker
//! picks it up via BLPOP and calls the internal endpoints above.

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, patch},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use subtle::ConstantTimeEq as _;

use crate::{
    auth::{
        middleware::AuthUser,
        rbac::{require_role, OrgRole},
    },
    crypto::decrypt_credential,
    errors::AppError,
    infrastructure::AppState,
};

/// Queue name for publishing jobs — mirrors worker types.rs.
const QUEUE_PUBLISHING: &str = "ct:queue:publishing";

/// Mount user-facing publishing routes (protected by Supabase Auth JWT middleware).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/",    get(list_handler).post(create_handler))
        .route("/:id", get(get_handler))
}

/// Mount internal publishing routes (protected by WORKER_API_TOKEN bearer auth).
pub fn internal_router() -> Router<AppState> {
    Router::new()
        .route("/:id",              patch(internal_status_handler))
        .route("/:id/exec-context", get(internal_exec_context_handler))
}

#[derive(Deserialize)]
struct ListQuery {
    organization_id: Uuid,
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
}

fn default_limit() -> i64 { 50 }

// ── GET /v1/publishing?organization_id=… ─────────────────────────────────────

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
        SELECT id, clip_id, destination_id, status, scheduled_at,
               started_at, completed_at, error_message, created_at
        FROM   publishing_jobs
        WHERE  organization_id = $1
        ORDER  BY created_at DESC
        LIMIT  $2 OFFSET $3
        "#,
        q.organization_id,
        q.limit,
        q.offset,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":              r.id,
        "clip_id":         r.clip_id,
        "destination_id":  r.destination_id,
        "status":          r.status,
        "scheduled_at":    r.scheduled_at,
        "started_at":      r.started_at,
        "completed_at":    r.completed_at,
        "error_message":   r.error_message,
        "created_at":      r.created_at,
    })).collect();

    Ok(Json(json!({ "data": data, "limit": q.limit, "offset": q.offset })))
}

// ── POST /v1/publishing ───────────────────────────────────────────────────────

#[derive(Deserialize)]
struct CreatePublishingJobBody {
    organization_id: Uuid,
    clip_id:         Uuid,
    destination_id:  Uuid,
    /// Optional scheduled time (ISO 8601). Null = publish immediately.
    scheduled_at:    Option<chrono::DateTime<chrono::Utc>>,
}

async fn create_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CreatePublishingJobBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Publisher, Editor, Administrator, and Owner may create publishing jobs
    require_role(&state.db, user.id, body.organization_id, OrgRole::Publisher).await?;

    let row = sqlx::query!(
        r#"
        INSERT INTO publishing_jobs (
            organization_id, clip_id, destination_id, status,
            scheduled_at, created_by
        )
        VALUES ($1, $2, $3, 'queued', $4, $5)
        RETURNING id, status, scheduled_at, created_at
        "#,
        body.organization_id,
        body.clip_id,
        body.destination_id,
        body.scheduled_at,
        user.id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    tracing::info!(
        user_id = %user.id,
        org_id  = %body.organization_id,
        job_id  = %row.id,
        "publishing job created"
    );

    // Enqueue into Redis immediately (unless scheduled for the future).
    // Scheduled jobs will be picked up by a future scheduler cron — for now
    // we enqueue everything immediately and let the worker check scheduled_at.
    let job_id = row.id;
    let envelope = serde_json::json!({
        "job_id":          job_id,
        "organization_id": body.organization_id,
        "job_type":        "publishing",
        "attempts":        0,
        "max_retries":     3,
        "enqueued_at":     chrono::Utc::now().to_rfc3339(),
        "queue_name":      QUEUE_PUBLISHING,
        "payload": {
            "publishing_job_id": job_id,
            "organization_id":   body.organization_id,
            "clip_id":           body.clip_id,
            "destination_id":    body.destination_id,
        }
    });

    let envelope_str = serde_json::to_string(&envelope)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("failed to serialize publishing job: {e}")))?;

    let mut redis_conn = state.redis
        .get_async_connection()
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!("redis connection failed: {e}")))?;

    redis::cmd("LPUSH")
        .arg(QUEUE_PUBLISHING)
        .arg(&envelope_str)
        .query_async::<_, ()>(&mut redis_conn)
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!("redis LPUSH failed: {e}")))?;

    tracing::info!(job_id = %job_id, "publishing job enqueued to Redis");

    Ok(Json(json!({
        "id":           row.id,
        "status":       row.status,
        "scheduled_at": row.scheduled_at,
        "created_at":   row.created_at,
    })))
}

// ── GET /v1/publishing/:id ────────────────────────────────────────────────────

async fn get_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT pj.id, pj.clip_id, pj.destination_id, pj.status,
               pj.scheduled_at, pj.started_at, pj.completed_at,
               pj.error_message, pj.created_at
        FROM   publishing_jobs pj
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
    .ok_or_else(|| AppError::NotFound("publishing job not found".into()))?;

    Ok(Json(json!({
        "id":             row.id,
        "clip_id":        row.clip_id,
        "destination_id": row.destination_id,
        "status":         row.status,
        "scheduled_at":   row.scheduled_at,
        "started_at":     row.started_at,
        "completed_at":   row.completed_at,
        "error_message":  row.error_message,
        "created_at":     row.created_at,
    })))
}

// ── Internal: GET /v1/internal/publishing/:id/exec-context ───────────────────
//
// Called by the worker to get everything it needs to execute the job:
//   - presigned R2 URL for the clip output_key (15-min TTL)
//   - decrypted destination RTMP URL + stream key
//
// Auth: Bearer WORKER_API_TOKEN (not Supabase JWT)

async fn internal_exec_context_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Validate worker API token — constant-time to prevent timing attacks.
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !publishing_constant_time_eq(token.as_bytes(), state.config.worker_api_token.as_bytes()) {
        return Err(AppError::Forbidden);
    }

    // Fetch job + clip output_key + destination credentials in one query.
    // Note: destinations.rtmp_url stores the *encrypted* RTMP URL blob
    //       (named without _encrypted suffix for historical reasons — see migration 006).
    //       destinations.stream_key_encrypted stores the encrypted stream key.
    let row = sqlx::query!(
        r#"
        SELECT
            pj.id,
            pj.clip_id,
            pj.destination_id,
            pj.organization_id,
            c.output_key        AS clip_output_key,
            d.rtmp_url          AS rtmp_url_enc,
            d.stream_key_encrypted,
            pj.scheduled_at
        FROM   publishing_jobs pj
        JOIN   clips c           ON c.id = pj.clip_id
        JOIN   destinations d    ON d.id = pj.destination_id
        WHERE  pj.id = $1
          AND  pj.status IN ('queued', 'running')
        "#,
        id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("publishing job not found or not runnable".into()))?;

    // Decrypt destination credentials
    let rtmp_url = row.rtmp_url_enc
        .as_deref()
        .map(|enc| decrypt_credential(&state.config.credential_encryption_key, enc))
        .transpose()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("credential decryption failed: {e}")))?
        .unwrap_or_default();

    let stream_key = row.stream_key_encrypted
        .as_deref()
        .map(|enc| decrypt_credential(&state.config.credential_encryption_key, enc))
        .transpose()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("credential decryption failed: {e}")))?
        .unwrap_or_default();

    // Generate presigned R2 GET URL for the clip (15 min TTL).
    // Reuses clips::service::presign_clip_download which builds the R2 client
    // synchronously (no async config resolution on every request).
    let clip_url = if let Some(ref output_key) = row.clip_output_key {
        crate::clips::service::presign_clip_download(&state.config, output_key, 900, None)
            .await
            .map_err(|e| AppError::Internal(anyhow::anyhow!("presign failed: {e}")))?
    } else {
        return Err(AppError::UnprocessableEntity(
            "clip has no output_key — not yet ready".into()
        ));
    };

    // Mark job as running
    sqlx::query!(
        "UPDATE publishing_jobs SET status = 'running', started_at = NOW() WHERE id = $1",
        id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    Ok(Json(json!({
        "clip_url":          clip_url,
        "rtmp_url":          rtmp_url,
        "stream_key":        stream_key,
        "max_duration_secs": 0,
    })))
}

// ── Internal: PATCH /v1/internal/publishing/:id ───────────────────────────────
//
// Called by the worker to report job completion or failure.
// Auth: Bearer WORKER_API_TOKEN (not Supabase JWT)

#[derive(Deserialize)]
struct InternalStatusUpdate {
    status:        String,
    error_message: Option<String>,
}

async fn internal_status_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<InternalStatusUpdate>,
) -> Result<StatusCode, AppError> {
    // Validate worker API token — constant-time to prevent timing attacks.
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !publishing_constant_time_eq(token.as_bytes(), state.config.worker_api_token.as_bytes()) {
        return Err(AppError::Forbidden);
    }

    let status = body.status.as_str();
    match status {
        "running" => {
            sqlx::query!(
                "UPDATE publishing_jobs SET status = 'running', started_at = COALESCE(started_at, NOW()) WHERE id = $1",
                id,
            )
            .execute(&state.db)
            .await
            .map_err(AppError::Database)?;
        }
        "completed" => {
            sqlx::query!(
                "UPDATE publishing_jobs SET status = 'completed', completed_at = NOW() WHERE id = $1",
                id,
            )
            .execute(&state.db)
            .await
            .map_err(AppError::Database)?;
        }
        "failed" => {
            sqlx::query!(
                "UPDATE publishing_jobs SET status = 'failed', completed_at = NOW(), error_message = $2 WHERE id = $1",
                id,
                body.error_message,
            )
            .execute(&state.db)
            .await
            .map_err(AppError::Database)?;
        }
        _ => return Err(AppError::BadRequest(format!("invalid status: {status}"))),
    }

    tracing::info!(job_id = %id, status = %status, "publishing job status updated by worker");
    Ok(StatusCode::NO_CONTENT)
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Constant-time byte slice comparison to prevent timing oracle attacks.
fn publishing_constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.ct_eq(b).into()
}
