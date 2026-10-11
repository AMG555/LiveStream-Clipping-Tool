//! HTTP handlers for the recordings domain.
//!
//! Routes:
//!   GET  /v1/recordings?stream_id=…      — list recording segments for a stream
//!   GET  /v1/recordings/:id              — get a single segment
//!   POST /v1/recordings/segments         — node agent reports a new segment (internal)
//!   POST /v1/recordings/segments/:id/archived — node agent reports R2 archival (internal)

use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;
use uuid::Uuid;

use crate::{
    auth::middleware::AuthUser,
    errors::AppError,
    infrastructure::AppState,
};

/// Mount recordings routes that require a user session (protected).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/",    get(list_handler))
        .route("/:id", get(get_handler))
}

/// Mount recordings routes that require NODE_API_TOKEN (internal node-to-API).
pub fn internal_router() -> Router<AppState> {
    Router::new()
        .route("/segments",                    post(ingest_segment_handler))
        .route("/segments/:segment_id/archived", post(segment_archived_handler))
}

#[derive(Deserialize)]
struct ListQuery {
    stream_id: Uuid,
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
}

fn default_limit() -> i64 { 100 }

// ── GET /v1/recordings?stream_id=… ───────────────────────────────────────────

async fn list_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Verify user can access this stream's org
    let accessible = sqlx::query_scalar!(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM streams s
            JOIN memberships m ON m.organization_id = s.organization_id
            WHERE s.id = $1 AND m.user_id = $2
        )
        "#,
        q.stream_id, user.id
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(false);

    if !accessible {
        return Err(AppError::NotFound("stream not found".into()));
    }

    let rows = sqlx::query!(
        r#"
        SELECT id, stream_id, media_node_id, start_time, end_time,
               duration_ms, storage_path, size_bytes, status, created_at
        FROM   recording_segments
        WHERE  stream_id = $1
        ORDER  BY start_time ASC
        LIMIT  $2 OFFSET $3
        "#,
        q.stream_id,
        q.limit,
        q.offset,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":            r.id,
        "stream_id":     r.stream_id,
        "media_node_id": r.media_node_id,
        "start_time":    r.start_time,
        "end_time":      r.end_time,
        "duration_ms":   r.duration_ms,
        "storage_path":  r.storage_path,
        "size_bytes":    r.size_bytes,
        "status":        r.status,
        "created_at":    r.created_at,
    })).collect();

    Ok(Json(json!({ "data": data, "limit": q.limit, "offset": q.offset })))
}

// ── GET /v1/recordings/:id ────────────────────────────────────────────────────

async fn get_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT rs.id, rs.stream_id, rs.media_node_id, rs.start_time, rs.end_time,
               rs.duration_ms, rs.storage_path, rs.size_bytes, rs.status, rs.created_at
        FROM   recording_segments rs
        JOIN   streams s ON s.id = rs.stream_id
        JOIN   memberships m ON m.organization_id = s.organization_id
        WHERE  rs.id = $1
          AND  m.user_id = $2
        "#,
        id,
        user.id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("recording segment not found".into()))?;

    Ok(Json(json!({
        "id":            row.id,
        "stream_id":     row.stream_id,
        "media_node_id": row.media_node_id,
        "start_time":    row.start_time,
        "end_time":      row.end_time,
        "duration_ms":   row.duration_ms,
        "storage_path":  row.storage_path,
        "size_bytes":    row.size_bytes,
        "status":        row.status,
        "created_at":    row.created_at,
    })))
}

// ── POST /v1/recordings/segments ─────────────────────────────────────────────
//
// Called by the MediaMTX monitoring agent on the media node when a new
// recording segment (.ts file) is finalized on local NVMe.
//
// This is an INTERNAL endpoint — in production it should be protected by
// network-layer restrictions (VPN / private network) and/or a node API token.
// The AuthUser extractor is kept for structural consistency, but node agents
// use a long-lived service token rather than a user JWT.

/// Body sent by the media node agent.
///
/// All timestamps are RFC3339 UTC. duration_ms is derived from start/end.
/// storage_path is the NVMe-local path (e.g. `/mnt/nvme/recordings/stream-123/11-15-00.ts`).
#[derive(Deserialize)]
pub struct IngestSegmentBody {
    /// The stream this segment belongs to (optional if stream_key is provided).
    pub stream_id:     Option<Uuid>,
    /// The stream key this segment belongs to (e.g. from folder name).
    pub stream_key:    Option<String>,
    /// The media node that produced this segment.
    pub media_node_id: Option<Uuid>,
    /// Segment start wall-clock time (UTC).
    pub start_time:    chrono::DateTime<chrono::Utc>,
    /// Segment end wall-clock time (UTC).
    pub end_time:      chrono::DateTime<chrono::Utc>,
    /// Local NVMe path — used by the clipping engine to locate segments.
    pub storage_path:  String,
    /// File size in bytes.
    pub size_bytes:    Option<i64>,
}

async fn ingest_segment_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<IngestSegmentBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    crate::media_nodes::handlers::require_node_token(&headers, &state)?;

    // Validate: end must be after start
    if body.end_time <= body.start_time {
        return Err(AppError::Validation(
            "end_time must be after start_time".into(),
        ));
    }

    // Derive duration_ms
    let duration_ms = (body.end_time - body.start_time).num_milliseconds();

    // Look up stream either by stream_id or stream_key
    let stream_opt = if let Some(sid) = body.stream_id {
        sqlx::query(
            "SELECT id, organization_id FROM streams WHERE id = $1 AND deleted_at IS NULL"
        )
        .bind(sid)
        .fetch_optional(&state.db)
        .await
        .map_err(AppError::Database)?
    } else if let Some(ref skey) = body.stream_key {
        sqlx::query(
            "SELECT id, organization_id FROM streams WHERE stream_key = $1 AND deleted_at IS NULL"
        )
        .bind(skey)
        .fetch_optional(&state.db)
        .await
        .map_err(AppError::Database)?
    } else {
        return Err(AppError::Validation("either stream_id or stream_key is required".into()));
    };

    let stream = stream_opt.ok_or_else(|| AppError::NotFound("stream not found".into()))?;
    let stream_id: Uuid = stream.try_get("id").map_err(AppError::Database)?;
    let org_id: Uuid = stream.try_get("organization_id").map_err(AppError::Database)?;

    let segment_row = sqlx::query(
        r#"
        INSERT INTO recording_segments
            (stream_id, media_node_id, organization_id, start_time, end_time,
             duration_ms, duration_secs, storage_path, size_bytes, status)
        VALUES ($1, $2, $3, $4, $5, $6, ROUND(($6::numeric / 1000.0), 3), $7, $8, 'available')
        ON CONFLICT (stream_id, storage_path) DO UPDATE
            SET updated_at = now()
        RETURNING id, stream_id, start_time, end_time, duration_ms, storage_path
        "#
    )
    .bind(stream_id)
    .bind(body.media_node_id)
    .bind(org_id)
    .bind(body.start_time)
    .bind(body.end_time)
    .bind(duration_ms)
    .bind(&body.storage_path)
    .bind(body.size_bytes)
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    let seg_id: Uuid = segment_row.try_get("id").map_err(AppError::Database)?;
    let seg_stream_id: Uuid = segment_row.try_get("stream_id").map_err(AppError::Database)?;
    let seg_start_time: chrono::DateTime<chrono::Utc> = segment_row.try_get("start_time").map_err(AppError::Database)?;
    let seg_end_time: chrono::DateTime<chrono::Utc> = segment_row.try_get("end_time").map_err(AppError::Database)?;
    let seg_duration_ms: i64 = segment_row.try_get("duration_ms").map_err(AppError::Database)?;
    let seg_storage_path: String = segment_row.try_get("storage_path").map_err(AppError::Database)?;

    // Emit domain event for usage metering and notifications
    let _ = state.event_bus.publish(crate::events::DomainEvent::RecordingSegmentArchived {
        segment_id:      seg_id,
        stream_id:       seg_stream_id,
        organization_id: org_id,
        storage_key:     seg_storage_path.clone(),
        size_bytes:      body.size_bytes.unwrap_or(0) as u64,
    });

    tracing::info!(
        segment_id    = %seg_id,
        stream_id     = %seg_stream_id,
        duration_ms   = seg_duration_ms,
        path          = %seg_storage_path,
        "recording segment ingested"
    );

    Ok(Json(json!({
        "id":           seg_id,
        "stream_id":    seg_stream_id,
        "start_time":   seg_start_time,
        "end_time":     seg_end_time,
        "duration_ms":  seg_duration_ms,
        "storage_path": seg_storage_path,
        "status":       "available",
    })))
}

// ── POST /v1/recordings/segments/:segment_id/archived ────────────────────────
//
// Called by the node's `sync-to-r2.sh` script after a segment has been
// successfully uploaded to Cloudflare R2. Updates the segment status to
// 'archived' and records the R2 storage key.
//
// Once archived, the segment can be safely removed from local NVMe after
// the configurable retention window (e.g. 48h).

#[derive(Deserialize)]
struct ArchiveSegmentBody {
    /// The R2 key where this segment was uploaded.
    /// Example: `org/<org_id>/recordings/<stream_id>/2025/01/15/11-15-00.ts`
    r2_key: String,
    /// Final size in bytes on R2 (may differ from NVMe due to compression).
    size_bytes: Option<i64>,
}

async fn segment_archived_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(segment_id): Path<Uuid>,
    Json(body): Json<ArchiveSegmentBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    crate::media_nodes::handlers::require_node_token(&headers, &state)?;
    let affected = sqlx::query!(
        r#"
        UPDATE recording_segments
        SET    status       = 'archived',
               storage_path = $2,
               size_bytes   = COALESCE($3, size_bytes),
               updated_at   = NOW()
        WHERE  id = $1
          AND  status != 'archived'
        "#,
        segment_id,
        body.r2_key,
        body.size_bytes,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        // Either already archived (idempotent) or not found
        tracing::debug!(segment_id = %segment_id, "segment archive: already archived or not found");
    } else {
        tracing::info!(
            segment_id = %segment_id,
            r2_key     = %body.r2_key,
            "recording segment archived to R2"
        );
    }

    Ok(Json(json!({
        "segment_id": segment_id,
        "status":     "archived",
        "r2_key":     body.r2_key,
    })))
}
