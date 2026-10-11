//! HTTP handlers for the clips domain.
//!
//! # Routes
//!
//! ```text
//! GET    /v1/clips                        — list clips for org
//! POST   /v1/clips                        — Mode 1: create clip from wall-clock range
//! GET    /v1/clips/:id                    — get a single clip
//! PATCH  /v1/clips/:id                    — update clip title (optimistic locking)
//! DELETE /v1/clips/:id                    — soft-delete clip
//! POST   /v1/clips/:id/export             — Mode 5: re-queue transcode with transforms
//!
//! POST   /v1/clips/last-n                 — Mode 2: clip last N seconds from now
//!
//! POST   /v1/clips/markers                — Mode 3: mark in-point (live stream)
//! GET    /v1/clips/markers                — list open markers for org
//! POST   /v1/clips/markers/:id/stop       — Mode 4: mark out-point → create clip
//! ```
//!
//! # Clip modes
//!
//! ```text
//! Mode 1 RANGE     POST /v1/clips             start_time + end_time UTC → segment resolve → ClipCopy job
//! Mode 2 LAST_N    POST /v1/clips/last-n       duration_secs → computed range → segment resolve → ClipCopy job
//! Mode 3 MARK_START POST /v1/clips/markers     records wall-clock now as in-point; returns marker_id
//! Mode 4 MARK_STOP POST /v1/clips/markers/:id/stop  closes marker → resolves to Mode 1 → ClipCopy job
//! Mode 5 EXPORT    POST /v1/clips/:id/export   re-encode existing clip with transforms
//! ```
//!
//! # Copy vs transcode decision
//!
//! `clip_copy`      — `-c copy` via concat demuxer. ~10–50× cheaper. Default for all modes 1-4.
//! `clip_transcode` — full decode+filter+encode. Only when user requests crop/logo/captions.
//!
//! # Segment resolution
//!
//! Modes 1, 2, 4 all call `clips::service::resolve_segments()` which:
//! 1. Queries `recording_segments` for segments overlapping the time range
//! 2. Detects gaps (>2s between segments) → 422 Unprocessable Entity
//! 3. Returns ordered `Vec<ResolvedSegment>` with trim offsets
//!
//! The resulting segment paths (NVMe local or R2 presigned URL) are embedded
//! directly into the `ClipCopyPayload` sent to the FFmpeg worker.

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use redis::AsyncCommands;
use serde::Deserialize;
use serde_json::json;
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::{
    auth::{
        middleware::AuthUser,
        rbac::{require_role, OrgRole},
    },
    errors::AppError,
    infrastructure::AppState,
    validation::{
        validate, CreateClipLastNInput, CreateClipRangeInput, CreateMarkerInput,
        StopMarkerInput, UpdateClipInput,
    },
};

use super::service::{clip_last_n_range, resolve_segments, validate_clip_range, validate_last_n_duration};

// ── Queue name constants ──────────────────────────────────────────────────────
// MUST match clippingtool-worker/src/jobs/types.rs::queues::* exactly.
const QUEUE_CLIP_COPY_HIGH:   &str = "ct:queue:clip-copy-high";
const QUEUE_CLIP_COPY_NORMAL: &str = "ct:queue:clip-copy-normal";
// Low-priority copy queue: used for background/bulk clip jobs that can wait.
// Consumed by WorkerPoolType::Copy and WorkerPoolType::Export workers.
const QUEUE_CLIP_COPY_LOW:          &str = "ct:queue:clip-copy-low";
const QUEUE_CLIP_TRANSCODE:         &str = "ct:queue:clip-transcode";
const QUEUE_CLIP_TRANSCODE_HEAVY:   &str = "ct:queue:clip-transcode-heavy";

// ── VideoPreset wire names ────────────────────────────────────────────────────
// These MUST match the serde(rename_all = "snake_case") output of the worker's
// VideoPreset enum in clippingtool-worker/src/jobs/types.rs.
// If you rename a VideoPreset variant, update both sides.
const VIDEO_PRESET_H264_HIGH: &str = "h264_high";

// ── Router ────────────────────────────────────────────────────────────────────

/// Mount clips routes (protected by Supabase Auth JWT middleware).
///
/// NOTE: `/markers` and `/last-n` routes MUST be registered before `/:id`
/// to prevent Axum from treating "markers" and "last-n" as UUIDs.
pub fn router() -> Router<AppState> {
    Router::new()
        // Clip collection + Mode 1 (range)
        .route("/",             get(list_handler).post(create_range_handler))
        // Mode 2: last-N
        .route("/last-n",       post(create_last_n_handler))
        // Mode 3 + marker list
        .route("/markers",      get(list_markers_handler).post(create_marker_handler))
        // Mode 4: marker stop
        .route("/markers/:id/stop", post(stop_marker_handler))
        // Single clip operations
        .route("/:id",          get(get_handler).patch(update_handler).delete(delete_handler))
        // Download presigned URL for a ready clip
        .route("/:id/download",   get(download_handler))
        // Presigned URL for the clip's thumbnail (JPG, 900 s TTL)
        .route("/:id/thumbnail",  get(thumbnail_handler))
        // Batch presigned thumbnails — single call for up to 50 clip IDs
        .route("/thumbnails/batch", post(batch_thumbnails_handler))
        // Mode 5: export (re-transcode with transforms)
        .route("/:id/export",     post(export_handler))
}

/// Mount internal clip status callback routes.
///
/// Called by the FFmpeg worker after a clip_copy or clip_transcode job finishes.
/// Auth: `Authorization: Bearer <WORKER_API_TOKEN>` (not a Supabase JWT).
///
/// Routes:
///   POST /v1/internal/clips/:id/complete  — worker reports successful R2 upload
///   POST /v1/internal/clips/:id/failed    — worker reports FFmpeg / upload failure
pub fn internal_router() -> Router<AppState> {
    Router::new()
        .route("/:id/complete", axum::routing::post(internal_complete_handler))
        .route("/:id/failed",   axum::routing::post(internal_failed_handler))
}

// ── Query params ──────────────────────────────────────────────────────────────

/// Cursor-based pagination for clip list.
///
/// `cursor` is the `created_at` timestamp of the last item on the previous page.
/// Omit on the first page. The response returns `next_cursor`; pass it back as
/// `cursor` to get the next page. `next_cursor` is null on the last page.
///
/// Replaces OFFSET pagination (O(n) at scale, non-deterministic under writes).
#[derive(Deserialize)]
struct ListQuery {
    organization_id: Uuid,
    #[serde(default = "default_limit")]
    limit:  i64,
    /// Opaque cursor: ISO 8601 `created_at` of the last seen clip.
    cursor: Option<chrono::DateTime<chrono::Utc>>,
    /// Optional status filter: "queued" | "processing" | "ready" | "failed"
    status: Option<String>,
}

fn default_limit() -> i64 { 50 }

// ── GET /v1/clips ─────────────────────────────────────────────────────────────

async fn list_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Clamp limit to [1, 200]
    let limit = q.limit.clamp(1, 200);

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
        SELECT id, title, status, source_asset_id, source_stream_id,
               start_time, end_time, start_offset_ms, end_offset_ms,
               output_key, version, created_at, updated_at
        FROM   clips
        WHERE  organization_id = $1
          AND  deleted_at IS NULL
          AND  ($4::text IS NULL OR status = $4)
          AND  ($3::timestamptz IS NULL OR created_at < $3)
        ORDER  BY created_at DESC
        LIMIT  $2
        "#,
        q.organization_id,
        limit + 1,   // +1 to detect next page
        q.cursor,
        q.status.as_deref(),
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let has_more = rows.len() as i64 > limit;
    let rows = if has_more { &rows[..limit as usize] } else { &rows[..] };

    let next_cursor = if has_more {
        rows.last().map(|r| r.created_at)
    } else {
        None
    };

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":               r.id,
        "organization_id":  q.organization_id,
        "title":            r.title,
        "status":           r.status,
        "source_asset_id":  r.source_asset_id,
        "source_stream_id": r.source_stream_id,
        "start_time":       r.start_time,
        "end_time":         r.end_time,
        "start_offset_ms":  r.start_offset_ms,
        "end_offset_ms":    r.end_offset_ms,
        "output_key":       r.output_key,
        "version":          r.version,
        "created_at":       r.created_at,
        "updated_at":       r.updated_at,
    })).collect();

    Ok(Json(json!({
        "data":        data,
        "limit":       limit,
        "offset":      0,
        "has_more":    has_more,
        "next_cursor": next_cursor,
    })))
}

// ── POST /v1/clips — Mode 1: wall-clock range ─────────────────────────────────

/// Mode 1 — RANGE: create a clip from explicit start_time + end_time wall-clock UTC.
///
/// Flow:
/// 1. Validate inputs
/// 2. Authorize caller (Editor role minimum)
/// 3. Resolve recording segments for the time range
/// 4. Insert clip record (status='queued')
/// 5. Build `ClipCopyPayload` with resolved segment paths + trim offsets
/// 6. LPUSH to Redis `ct:queue:clip-copy-*`
/// 7. Record `processing_jobs` row
/// 8. Return clip + job metadata
#[derive(Deserialize)]
struct CreateClipRangeBody {
    organization_id: Uuid,
    /// Set true when the clip needs re-encoding (crop/logo/captions).
    /// Default: false — stream copy for speed and cost.
    #[serde(default)]
    needs_transcode: bool,
    /// When true, use the high-priority copy queue.
    #[serde(default)]
    high_priority: bool,
    #[serde(flatten)]
    input: CreateClipRangeInput,
}

async fn create_range_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    Json(body): Json<CreateClipRangeBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    validate(&body.input)?;

    // Must reference exactly one source
    if body.input.source_stream_id.is_none() && body.input.source_asset_id.is_none() {
        return Err(AppError::Validation(
            "one of source_stream_id or source_asset_id is required".into(),
        ));
    }

    // Validate wall-clock range (end > start, not in future, ≤ 2h)
    validate_clip_range(body.input.start_time, body.input.end_time)?;

    // Editor, Administrator, Owner may create clips
    require_role(&state.db, user.id, body.organization_id, OrgRole::Editor).await?;

    // ── Segment resolution (stream clips only) ────────────────────────────────
    // Asset-based clips don't use the DVR segment index.
    let (segment_paths, start_offset_secs, end_offset_secs, duration_secs, has_archived) =
        if let Some(stream_id) = body.input.source_stream_id {
            let resolution = resolve_segments(
                &state.db,
                &state.config,
                stream_id,
                body.organization_id,
                body.input.start_time,
                body.input.end_time,
            ).await?;

            let paths: Vec<String> = resolution.segments.iter()
                .map(|s| s.source_path.clone())
                .collect();

            (
                paths,
                resolution.start_trim_secs,
                resolution.end_trim_secs,
                resolution.actual_duration_secs,
                resolution.has_archived_segments,
            )
        } else {
            // Asset-based clip: source path comes from the asset record
            let asset = sqlx::query!(
                "SELECT storage_key FROM assets WHERE id = $1 AND organization_id = $2 AND deleted_at IS NULL",
                body.input.source_asset_id.unwrap(),
                body.organization_id,
            )
            .fetch_optional(&state.db)
            .await
            .map_err(AppError::Database)?
            .ok_or_else(|| AppError::NotFound("source asset not found".into()))?;

            let storage_key = asset.storage_key
                .ok_or_else(|| AppError::Validation("asset has no storage key — upload may still be in progress".into()))?;

            let dur = (body.input.end_time - body.input.start_time).num_milliseconds() as f64 / 1000.0;
            (vec![storage_key], 0.0, dur, dur, false)
        };

    // ── 1. Insert clip record ─────────────────────────────────────────────────
    let start_ms = body.input.start_time.timestamp_millis();
    let end_ms   = body.input.end_time.timestamp_millis();

    let row = sqlx::query!(
        r#"
        INSERT INTO clips (
            organization_id, title, status,
            source_asset_id, source_stream_id,
            start_time, end_time,
            start_offset_ms, end_offset_ms,
            created_by, version
        )
        VALUES ($1, $2, 'queued', $3, $4, $5, $6, $7, $8, $9, 1)
        RETURNING id, title, status, version, created_at
        "#,
        body.organization_id,
        body.input.title,
        body.input.source_asset_id,
        body.input.source_stream_id,
        body.input.start_time,
        body.input.end_time,
        start_ms,
        end_ms,
        user.id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    // ── 2. Build and enqueue job ──────────────────────────────────────────────
    enqueue_clip_copy_job(
        &state,
        row.id,
        body.organization_id,
        segment_paths,
        start_offset_secs,
        end_offset_secs,
        duration_secs,
        body.needs_transcode,
        body.high_priority,
        has_archived,
        user.id,
    ).await?;

    let duration_secs_u64 = duration_secs.max(0.0) as u64;
    let _ = state.event_bus.publish(crate::events::DomainEvent::ClipCreated {
        clip_id:         row.id,
        organization_id: body.organization_id,
        created_by:      user.id,
        duration_secs:   duration_secs_u64,
    });

    tracing::info!(
        user_id  = %user.id,
        org_id   = %body.organization_id,
        clip_id  = %row.id,
        start    = %body.input.start_time,
        end      = %body.input.end_time,
        archived = has_archived,
        "clip created (mode=range)"
    );

    Ok(Json(json!({
        "id":           row.id,
        "title":        row.title,
        "status":       row.status,
        "version":      row.version,
        "created_at":   row.created_at,
        "start_time":   body.input.start_time,
        "end_time":     body.input.end_time,
        "duration_secs": duration_secs,
        "has_archived_segments": has_archived,
        "message": "Clip queued. Poll GET /v1/clips/:id for status.",
    })))
}

// ── POST /v1/clips/last-n — Mode 2 ───────────────────────────────────────────

/// Mode 2 — LAST_N: clip the last N seconds from the current live edge.
///
/// The time range is calculated server-side:
///   end   = now() - 1s  (1s behind live edge to ensure last segment is finalized)
///   start = end - duration_secs
///
/// Segment resolution then proceeds identically to Mode 1.
#[derive(Deserialize)]
struct CreateLastNBody {
    organization_id: Uuid,
    #[serde(default)]
    high_priority: bool,
    #[serde(flatten)]
    input: CreateClipLastNInput,
}

async fn create_last_n_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    Json(body): Json<CreateLastNBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    validate(&body.input)?;
    validate_last_n_duration(body.input.duration_secs)?;

    require_role(&state.db, user.id, body.organization_id, OrgRole::Editor).await?;

    // Calculate time range from current live edge
    let (mut start_time, mut end_time) = clip_last_n_range(body.input.duration_secs);

    // If live segments are available, align end_time to the latest available segment
    // so we don't request future/unfinalized segments.
    let latest_segment_end: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
        "SELECT max(end_time) FROM recording_segments WHERE stream_id = $1 AND status IN ('available', 'archived')"
    )
    .bind(body.input.source_stream_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    if let Some(latest_end) = latest_segment_end {
        if latest_end < end_time {
            end_time = latest_end;
            start_time = end_time - chrono::Duration::seconds(body.input.duration_secs as i64);
        }
    }

    // Resolve segments (same as Mode 1)
    let resolution = resolve_segments(
        &state.db,
        &state.config,
        body.input.source_stream_id,
        body.organization_id,
        start_time,
        end_time,
    ).await?;

    let segment_paths: Vec<String> = resolution.segments.iter()
        .map(|s| s.source_path.clone())
        .collect();

    // Insert clip record
    let start_ms = start_time.timestamp_millis();
    let end_ms   = end_time.timestamp_millis();

    let row = sqlx::query!(
        r#"
        INSERT INTO clips (
            organization_id, title, status,
            source_stream_id,
            start_time, end_time,
            start_offset_ms, end_offset_ms,
            created_by, version
        )
        VALUES ($1, $2, 'queued', $3, $4, $5, $6, $7, $8, 1)
        RETURNING id, title, status, version, created_at
        "#,
        body.organization_id,
        body.input.title,
        body.input.source_stream_id,
        start_time,
        end_time,
        start_ms,
        end_ms,
        user.id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    enqueue_clip_copy_job(
        &state,
        row.id,
        body.organization_id,
        segment_paths,
        resolution.start_trim_secs,
        resolution.end_trim_secs,
        resolution.actual_duration_secs,
        false, // never transcode for last-N
        body.high_priority,
        resolution.has_archived_segments,
        user.id,
    ).await?;

    let _ = state.event_bus.publish(crate::events::DomainEvent::ClipCreated {
        clip_id:         row.id,
        organization_id: body.organization_id,
        created_by:      user.id,
        duration_secs:   body.input.duration_secs as u64,
    });

    tracing::info!(
        user_id       = %user.id,
        org_id        = %body.organization_id,
        clip_id       = %row.id,
        duration_secs = body.input.duration_secs,
        start         = %start_time,
        end           = %end_time,
        "clip created (mode=last-n)"
    );

    Ok(Json(json!({
        "id":           row.id,
        "title":        row.title,
        "status":       row.status,
        "version":      row.version,
        "created_at":   row.created_at,
        "start_time":   start_time,
        "end_time":     end_time,
        "duration_secs": body.input.duration_secs,
        "has_archived_segments": resolution.has_archived_segments,
        "message": "Clip queued. Poll GET /v1/clips/:id for status.",
    })))
}

// ── POST /v1/clips/markers — Mode 3 ──────────────────────────────────────────

/// Mode 3 — MARK_START: record the current wall-clock time as a clip in-point.
///
/// The marker is stored in `live_clip_markers` with status='open'.
/// The caller receives a `marker_id` which they use with Mode 4 to close it.
///
/// This is the "I want to clip this moment" button — typically shown as a
/// single button in the editor UI during a live broadcast.
#[derive(Deserialize)]
struct CreateMarkerBody {
    organization_id: Uuid,
    #[serde(flatten)]
    input: CreateMarkerInput,
}

async fn create_marker_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    Json(body): Json<CreateMarkerBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    validate(&body.input)?;

    require_role(&state.db, user.id, body.organization_id, OrgRole::Editor).await?;

    // Verify the stream exists and belongs to this org
    let stream_exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM streams WHERE id = $1 AND organization_id = $2 AND deleted_at IS NULL)",
        body.input.source_stream_id,
        body.organization_id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(false);

    if !stream_exists {
        return Err(AppError::NotFound("stream not found in this organization".into()));
    }

    let marked_at = chrono::Utc::now();

    let row = sqlx::query!(
        r#"
        INSERT INTO live_clip_markers (
            organization_id, stream_id, created_by, marked_at, status, label
        )
        VALUES ($1, $2, $3, $4, 'open', $5)
        RETURNING id, marked_at
        "#,
        body.organization_id,
        body.input.source_stream_id,
        user.id,
        marked_at,
        body.input.label.as_deref(),
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    tracing::info!(
        user_id   = %user.id,
        org_id    = %body.organization_id,
        marker_id = %row.id,
        stream_id = %body.input.source_stream_id,
        "marker created (mode=mark_start)"
    );

    Ok(Json(json!({
        "marker_id":  row.id,
        "stream_id":  body.input.source_stream_id,
        "marked_at":  row.marked_at,
        "status":     "open",
        "message":    "Marker recorded. POST /v1/clips/markers/:id/stop to close and create clip.",
    })))
}

// ── GET /v1/clips/markers ─────────────────────────────────────────────────────

#[derive(Deserialize)]
struct ListMarkersQuery {
    organization_id: Uuid,
    #[serde(default = "default_limit")]
    limit: i64,
}

async fn list_markers_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    Query(q): Query<ListMarkersQuery>,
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
        SELECT id, stream_id, created_by, marked_at, stopped_at, status, label, clip_id
        FROM   live_clip_markers
        WHERE  organization_id = $1
          AND  status IN ('open', 'stopped')
        ORDER  BY marked_at DESC
        LIMIT  $2
        "#,
        q.organization_id,
        q.limit,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":         r.id,
        "stream_id":  r.stream_id,
        "created_by": r.created_by,
        "marked_at":  r.marked_at,
        "stopped_at": r.stopped_at,
        "status":     r.status,
        "label":      r.label,
        "clip_id":    r.clip_id,
    })).collect();

    Ok(Json(json!({ "data": data })))
}

// ── POST /v1/clips/markers/:id/stop — Mode 4 ─────────────────────────────────

/// Mode 4 — MARK_STOP: close an open marker and create a clip from the marked range.
///
/// Flow:
/// 1. Load the marker — must be 'open' and belong to the caller's org
/// 2. Record stopped_at = now()
/// 3. If `create_clip = true` (default):
///    a. Resolve segments from `marked_at` → `stopped_at`
///    b. Insert clip record
///    c. Enqueue ClipCopy job
/// 4. Mark marker as 'stopped' with optional clip_id linkage
#[derive(Deserialize)]
struct StopMarkerBodyOuter {
    organization_id: Uuid,
    #[serde(flatten)]
    input: StopMarkerInput,
}

async fn stop_marker_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    Path(marker_id): Path<Uuid>,
    Json(body): Json<StopMarkerBodyOuter>,
) -> Result<Json<serde_json::Value>, AppError> {
    validate(&body.input)?;

    require_role(&state.db, user.id, body.organization_id, OrgRole::Editor).await?;

    // Load and validate the marker
    let marker = sqlx::query!(
        r#"
        SELECT id, stream_id, marked_at, status
        FROM   live_clip_markers
        WHERE  id              = $1
          AND  organization_id = $2
        "#,
        marker_id,
        body.organization_id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("marker not found".into()))?;

    if marker.status != "open" {
        return Err(AppError::Conflict(format!(
            "marker is '{}' — only open markers can be stopped",
            marker.status
        )));
    }

    let stopped_at = chrono::Utc::now();

    // Validate the resulting range (at least 1s)
    validate_clip_range(marker.marked_at, stopped_at)?;

    let mut clip_id: Option<Uuid> = None;

    if body.input.create_clip {
        // Resolve segments for the marked range
        let resolution = resolve_segments(
            &state.db,
            &state.config,
            marker.stream_id,
            body.organization_id,
            marker.marked_at,
            stopped_at,
        ).await?;

        let segment_paths: Vec<String> = resolution.segments.iter()
            .map(|s| s.source_path.clone())
            .collect();

        let start_ms = marker.marked_at.timestamp_millis();
        let end_ms   = stopped_at.timestamp_millis();

        let row = sqlx::query!(
            r#"
            INSERT INTO clips (
                organization_id, title, status,
                source_stream_id,
                start_time, end_time,
                start_offset_ms, end_offset_ms,
                created_by, version
            )
            VALUES ($1, $2, 'queued', $3, $4, $5, $6, $7, $8, 1)
            RETURNING id, title, status, version, created_at
            "#,
            body.organization_id,
            body.input.title,
            marker.stream_id,
            marker.marked_at,
            stopped_at,
            start_ms,
            end_ms,
            user.id,
        )
        .fetch_one(&state.db)
        .await
        .map_err(AppError::Database)?;

        clip_id = Some(row.id);

        enqueue_clip_copy_job(
            &state,
            row.id,
            body.organization_id,
            segment_paths,
            resolution.start_trim_secs,
            resolution.end_trim_secs,
            resolution.actual_duration_secs,
            false, // stream copy by default
            body.input.high_priority,
            resolution.has_archived_segments,
            user.id,
        ).await?;

        let _ = state.event_bus.publish(crate::events::DomainEvent::ClipCreated {
            clip_id:         row.id,
            organization_id: body.organization_id,
            created_by:      user.id,
            duration_secs:   resolution.actual_duration_secs as u64,
        });

        tracing::info!(
            user_id   = %user.id,
            marker_id = %marker_id,
            clip_id   = %row.id,
            start     = %marker.marked_at,
            end       = %stopped_at,
            "clip created from marker (mode=mark_stop)"
        );
    }

    // Close the marker
    sqlx::query!(
        r#"
        UPDATE live_clip_markers
        SET    status     = 'stopped',
               stopped_at = $2,
               clip_id    = $3
        WHERE  id = $1
        "#,
        marker_id,
        stopped_at,
        clip_id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    Ok(Json(json!({
        "marker_id":  marker_id,
        "status":     "stopped",
        "marked_at":  marker.marked_at,
        "stopped_at": stopped_at,
        "clip_id":    clip_id,
        "message": if body.input.create_clip {
            "Marker stopped and clip queued. Poll GET /v1/clips/:id for status."
        } else {
            "Marker stopped. No clip was created."
        },
    })))
}

// ── GET /v1/clips/:id ─────────────────────────────────────────────────────────

async fn get_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT c.id, c.title, c.status, c.source_asset_id, c.source_stream_id,
               c.start_time, c.end_time, c.start_offset_ms, c.end_offset_ms,
               c.output_key, c.version, c.organization_id,
               c.created_at, c.updated_at
        FROM   clips c
        JOIN   memberships m ON m.organization_id = c.organization_id
        WHERE  c.id = $1
          AND  m.user_id = $2
          AND  c.deleted_at IS NULL
        "#,
        id,
        user.id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("clip not found".into()))?;

    Ok(Json(json!({
        "id":               row.id,
        "title":            row.title,
        "status":           row.status,
        "source_asset_id":  row.source_asset_id,
        "source_stream_id": row.source_stream_id,
        "start_time":       row.start_time,
        "end_time":         row.end_time,
        "start_offset_ms":  row.start_offset_ms,
        "end_offset_ms":    row.end_offset_ms,
        "output_key":       row.output_key,
        "version":          row.version,
        "organization_id":  row.organization_id,
        "created_at":       row.created_at,
        "updated_at":       row.updated_at,
    })))
}

fn extract_client_base_url(headers: &HeaderMap) -> String {
    let proto = headers.get("x-forwarded-proto").and_then(|v| v.to_str().ok()).unwrap_or("http");
    let host = headers.get("x-forwarded-host").or_else(|| headers.get("host")).and_then(|v| v.to_str().ok()).unwrap_or("localhost:8080");
    format!("{}://{}", proto, host)
}

// ── GET /v1/clips/:id/download ────────────────────────────────────────────────

/// Generate a time-limited presigned R2 GET URL for a ready clip.
///
/// Returns a 1-hour presigned HTTPS URL. The frontend uses this for the
/// download button and the video player `src` attribute.
///
/// Returns 422 if the clip is not yet ready (no `output_key` set).
async fn download_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT c.output_key, c.status, c.organization_id
        FROM   clips c
        JOIN   memberships m ON m.organization_id = c.organization_id
        WHERE  c.id = $1
          AND  m.user_id = $2
          AND  c.deleted_at IS NULL
        "#,
        id,
        user.id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("clip not found".into()))?;

    let output_key = row.output_key.ok_or_else(|| AppError::UnprocessableEntity(
        format!("clip is '{}' — download URL is only available when status is 'ready'", row.status)
    ))?;

    // Build a presigned GET URL valid for 1 hour.
    // Reuses the same R2 client helper from clips/service.rs.
    let base_url = extract_client_base_url(&headers);
    let url = super::service::presign_clip_download(
        &state.config,
        &output_key,
        3600, // 1 hour TTL
        Some(&base_url),
    )
    .await
    .map_err(|e| AppError::Internal(anyhow::anyhow!("R2 presign failed: {}", e)))?;

    Ok(Json(json!({
        "url":        url,
        "output_key": output_key,
        "expires_in": 3600,
    })))
}

// ── GET /v1/clips/:id/thumbnail ───────────────────────────────────────────────

/// Returns a 15-minute presigned GET URL for the clip's thumbnail JPG.
///
/// Thumbnail key is derived from `output_key` by convention:
///   `org/<org>/clips/<id>/output.mp4` → `org/<org>/clips/<id>/output_thumb.jpg`
///
/// Returns 404 if the clip is not found or not owned by the caller.
/// Returns 422 if the clip has no `output_key` (not yet ready).
async fn thumbnail_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT c.output_key, c.status, c.organization_id
        FROM   clips c
        JOIN   memberships m ON m.organization_id = c.organization_id
        WHERE  c.id = $1
          AND  m.user_id = $2
          AND  c.deleted_at IS NULL
        "#,
        id,
        user.id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("clip not found".into()))?;

    let output_key = row.output_key.ok_or_else(|| AppError::UnprocessableEntity(
        format!("clip is '{}' — thumbnail is only available when status is 'ready'", row.status)
    ))?;

    // Derive thumbnail key from output key by convention.
    // output_key example: "org/<org>/clips/<id>/output.mp4"
    // thumb_key example:  "org/<org>/clips/<id>/output_thumb.jpg"
    let thumb_key = output_key
        .rsplit_once('.')
        .map(|(stem, _ext)| format!("{}_thumb.jpg", stem))
        .unwrap_or_else(|| format!("{}_thumb.jpg", output_key));

    let base_url = extract_client_base_url(&headers);
    let url = super::service::presign_clip_download(
        &state.config,
        &thumb_key,
        900, // 15 minute TTL for thumbnails
        Some(&base_url),
    )
    .await
    .map_err(|e| AppError::Internal(anyhow::anyhow!("R2 presign failed for thumbnail: {}", e)))?;

    Ok(Json(json!({
        "url":        url,
        "thumb_key":  thumb_key,
        "expires_in": 900,
    })))
}

// ── POST /v1/clips/thumbnails/batch ──────────────────────────────────────────

/// Returns presigned thumbnail URLs for up to 50 clip IDs in a single call.
///
/// This avoids N round-trips when rendering a clip grid. Any clip IDs that
/// are not found, not ready, or not owned by the caller are silently omitted
/// from the response (no partial-failure error — callers should render a
/// placeholder for missing thumbnails).
///
/// Request body:
/// ```json
/// { "clip_ids": ["uuid1", "uuid2", ...] }
/// ```
///
/// Response:
/// ```json
/// {
///   "thumbnails": [
///     { "clip_id": "uuid1", "url": "https://...", "expires_in": 900 },
///     ...
///   ]
/// }
/// ```
#[derive(Deserialize)]
struct BatchThumbnailsBody {
    #[serde(rename = "clip_ids")]
    ids: Vec<Uuid>,
}

async fn batch_thumbnails_handler(
    State(state): State<AppState>,
    user: AuthUser,
    headers: HeaderMap,
    Json(body): Json<BatchThumbnailsBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Hard cap — prevents memory exhaustion and unbounded R2 presign calls
    const MAX_BATCH: usize = 50;
    let ids: Vec<Uuid> = body.ids.into_iter().take(MAX_BATCH).collect();

    if ids.is_empty() {
        return Ok(Json(json!({ "thumbnails": [] })));
    }

    // Fetch output_keys for all clips the caller owns in one query
    let rows = sqlx::query!(
        r#"
        SELECT c.id, c.output_key
        FROM   clips c
        JOIN   memberships m ON m.organization_id = c.organization_id
        WHERE  c.id        = ANY($1)
          AND  m.user_id   = $2
          AND  c.status    = 'ready'
          AND  c.output_key IS NOT NULL
          AND  c.deleted_at IS NULL
        "#,
        &ids as &[Uuid],
        user.id,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let base_url = extract_client_base_url(&headers);

    // Build presigned URLs concurrently (bounded by tokio task scheduler)
    let mut thumbnails = Vec::with_capacity(rows.len());
    for row in &rows {
        let Some(ref output_key) = row.output_key else { continue; };
        let thumb_key = output_key
            .rsplit_once('.')
            .map(|(stem, _)| format!("{}_thumb.jpg", stem))
            .unwrap_or_else(|| format!("{}_thumb.jpg", output_key));

        match super::service::presign_clip_download(&state.config, &thumb_key, 900, Some(&base_url)).await {
            Ok(url) => thumbnails.push(json!({
                "clip_id":    row.id,
                "url":        url,
                "expires_in": 900,
            })),
            Err(e) => {
                // Log but don't fail the whole batch for one bad key
                tracing::warn!(
                    clip_id  = %row.id,
                    thumb_key = %thumb_key,
                    error    = %e,
                    "batch_thumbnails: presign failed — skipping"
                );
            }
        }
    }

    Ok(Json(json!({ "thumbnails": thumbnails })))
}

// ── PATCH /v1/clips/:id ───────────────────────────────────────────────────────

/// Optimistic locking: caller must send `version` matching the current DB value.
/// Version mismatch → 409 Conflict (another editor saved first).
#[derive(Deserialize)]
struct UpdateClipBody {
    /// Must match current DB version — optimistic concurrency control.
    version: i32,
    #[serde(flatten)]
    input: UpdateClipInput,
}

async fn update_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateClipBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    validate(&body.input)?;

    let row = sqlx::query!(
        r#"
        UPDATE clips c
        SET    title      = COALESCE($4, c.title),
               version    = c.version + 1,
               updated_at = NOW()
        FROM   memberships m
        WHERE  c.id              = $1
          AND  m.organization_id = c.organization_id
          AND  m.user_id         = $2
          AND  c.version         = $3
          AND  c.deleted_at IS NULL
        RETURNING c.id, c.title, c.status, c.version, c.updated_at
        "#,
        id,
        user.id,
        body.version,
        body.input.title.as_deref(),
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    match row {
        Some(r) => Ok(Json(json!({
            "id":         r.id,
            "title":      r.title,
            "status":     r.status,
            "version":    r.version,
            "updated_at": r.updated_at,
        }))),
        None => Err(AppError::Conflict(
            "clip was modified by another editor or does not exist".into(),
        )),
    }
}

// ── DELETE /v1/clips/:id ──────────────────────────────────────────────────────

async fn delete_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Fetch org_id from clip, then immediately verify membership + admin role.
    // require_role returns NotFound for non-members, preventing org enumeration.
    // Note: clips.organization_id is immutable after creation, so there is no
    // meaningful TOCTOU gap between this read and the membership check below.
    let org_id: Option<Uuid> = sqlx::query_scalar!(
        "SELECT organization_id FROM clips WHERE id = $1 AND deleted_at IS NULL",
        id
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    let org_id = org_id.ok_or_else(|| AppError::NotFound("clip not found".into()))?;
    require_role(&state.db, user.id, org_id, OrgRole::Administrator).await?;

    let affected = sqlx::query!(
        "UPDATE clips SET deleted_at = NOW(), updated_at = NOW()
         WHERE id = $1 AND deleted_at IS NULL",
        id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        return Err(AppError::NotFound("clip not found".into()));
    }

    let _ = state.event_bus.publish(crate::events::DomainEvent::ClipDeleted {
        clip_id:         id,
        organization_id: org_id,
    });

    tracing::info!(user_id = %user.id, clip_id = %id, "clip deleted");
    Ok(Json(json!({ "deleted": true })))
}

// ── POST /v1/clips/:id/export — Mode 5 ───────────────────────────────────────

/// Mode 5 — EXPORT: re-encode an existing clip with transforms.
///
/// Used when an editor wants to apply crop/logo/captions after the initial
/// copy job has completed. A new `clip_transcode` job is enqueued.
/// The output replaces (or extends) the previous `output_key` on completion.
#[derive(Deserialize)]
struct ExportBody {
    /// Branding preset to apply during encoding.
    branding_preset_id: Option<Uuid>,
    /// Target aspect ratio: "16:9" | "9:16" | "1:1" | "4:3"
    aspect_ratio: Option<String>,
    /// Custom crop filter
    crop_filter: Option<String>,
    /// Caption / text overlay
    text_overlay: Option<serde_json::Value>,
    /// Logo watermark key
    logo_key: Option<String>,
    /// Logo position ("top_left", "top_right", "bottom_left", "bottom_right")
    logo_position: Option<String>,
}

async fn export_handler(
    State(state): State<AppState>,
    user:  AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<ExportBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    let clip = sqlx::query!(
        r#"
        SELECT c.id, c.organization_id, c.status, c.output_key,
               c.source_asset_id, c.source_stream_id,
               c.start_time, c.end_time,
               c.start_offset_ms, c.end_offset_ms
        FROM   clips c
        JOIN   memberships m ON m.organization_id = c.organization_id
        WHERE  c.id = $1
          AND  m.user_id = $2
          AND  c.deleted_at IS NULL
        "#,
        id,
        user.id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("clip not found".into()))?;

    require_role(&state.db, user.id, clip.organization_id, OrgRole::Editor).await?;

    // The source for re-encoding is the clip's existing MP4 output in R2.
    // A clip must be in 'ready' status with output_key populated before it
    // can be re-encoded — otherwise the worker has no valid input file.
    let source_output_key = clip.output_key.ok_or_else(|| AppError::UnprocessableEntity(
        format!(
            "clip is '{}' — export is only available when the clip is 'ready' (output_key must be set)",
            clip.status
        )
    ))?;

    // Presign the source key for a 15-minute TTL — long enough for the worker to
    // download the file even under queue pressure, but short enough to limit exposure.
    let source_path = super::service::presign_clip_download(
        &state.config,
        &source_output_key,
        900, // 15 minutes
        None,
    )
    .await
    .map_err(|e| AppError::Internal(anyhow::anyhow!("R2 presign for export source failed: {}", e)))?;

    let job_id = Uuid::new_v4();
    // Output key: always .mp4 (VP9/webm is not exposed via the export API)
    let output_key = format!("org/{}/clips/{}/export-{}.mp4", clip.organization_id, id, job_id);

    // Inner ClipTranscodePayload — fields the worker deserialises from envelope.payload.
    // `video_preset` uses the serde snake_case representation of VideoPreset::H264High.
    let transcode_payload = serde_json::json!({
        "clip_id":            id,
        "organization_id":    clip.organization_id,
        "source_path":        source_path,
        "output_key":         output_key,
        "aspect_ratio":       body.aspect_ratio,
        "crop_filter":        body.crop_filter,
        "text_overlay":       body.text_overlay,
        "logo_key":           body.logo_key,
        "logo_position":      body.logo_position,
        "generate_thumbnail": true,
        "video_preset":       VIDEO_PRESET_H264_HIGH,
        "crf":                23u8,
        "audio_bitrate_kbps": 128u32,
        // source_audio_codec / source_audio_sample_rate left absent so the worker
        // defaults to re-encode (safe; probe data not available at enqueue time)
    });

    // Wrap in JobEnvelope shape expected by the worker queue consumer
    let trace_id = format!("ct-{}", uuid::Uuid::new_v4());
    let job_body = serde_json::json!({
        "job_id":          job_id,
        "organization_id": clip.organization_id,
        "job_type":        "clip_transcode",
        "attempts":        0,
        "max_retries":     3u32,
        "trace_id":        trace_id,
        "enqueued_at":     chrono::Utc::now().to_rfc3339(),
        "payload":         transcode_payload,
    });

    let job_str = serde_json::to_string(&job_body)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("job serialize: {}", e)))?;

    let duration_ms = match (clip.start_time, clip.end_time) {
        (Some(s), Some(e)) => (e - s).num_milliseconds(),
        _ => clip.end_offset_ms - clip.start_offset_ms,
    };

    // Segregate heavy jobs (>10m clips) to prevent Head-of-Line blocking on fast cuts
    let (target_queue, target_pool) = if duration_ms > 600_000 {
        (QUEUE_CLIP_TRANSCODE_HEAVY, "cpu")
    } else {
        (QUEUE_CLIP_TRANSCODE, "cpu")
    };

    state.enqueue_job_with_retry(target_queue, &job_str)
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!("redis enqueue with retry: {}", e)))?;

    sqlx::query!(
        "UPDATE clips SET status = 'processing', updated_at = NOW() WHERE id = $1",
        id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    let db_queue_name = match target_queue.strip_prefix("ct:queue:").unwrap_or(target_queue) {
        "clip-transcode-heavy" => "clip-transcode",
        other => other,
    };

    sqlx::query(
        r#"
        INSERT INTO processing_jobs
            (id, clip_id, organization_id, job_type, payload, status,
             queue_name, worker_pool_type, priority, enqueued_at)
        VALUES ($1, $2, $3, 'clip_transcode', $4, 'pending', $5, $6, 'normal', NOW())
        "#
    )
    .bind(job_id)
    .bind(id)
    .bind(clip.organization_id)
    .bind(&transcode_payload)
    .bind(db_queue_name)
    .bind(target_pool)
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    let _ = state.event_bus.publish(crate::events::DomainEvent::ClipProcessingStarted {
        clip_id:         id,
        organization_id: clip.organization_id,
        job_type:        "transcode".into(),
    });

    tracing::info!(
        user_id = %user.id,
        clip_id = %id,
        job_id  = %job_id,
        "clip export (mode=transcode) enqueued"
    );

    Ok(Json(json!({
        "clip_id":  id,
        "job_id":   job_id,
        "queue":    target_queue,
        "status":   "processing",
        "message":  "Export job enqueued. Poll GET /v1/clips/:id for status.",
    })))
}

// ── Shared helper: enqueue ClipCopy job ──────────────────────────────────────

/// Build a ClipCopy (or ClipTranscode) job and push it to the correct Redis queue.
///
/// This is called by Modes 1, 2, and 4 — all of which resolve segments and
/// create a clip record before calling this function.
#[allow(clippy::too_many_arguments)]
async fn enqueue_clip_copy_job(
    state:             &AppState,
    clip_id:           Uuid,
    organization_id:   Uuid,
    segment_paths:     Vec<String>,
    start_offset_secs: f64,
    end_offset_secs:   f64,
    duration_secs:     f64,
    needs_transcode:   bool,
    high_priority:     bool,
    has_archived:      bool,
    user_id:           Uuid,
) -> Result<(), AppError> {
    // Three-tier priority:
    //   transcode → cpu pool queue (always separate — full decode/encode)
    //   copy high → clip-copy-high (interactive clips, fast path expected)
    //   copy normal → clip-copy-normal (standard user-initiated clips)
    //
    // NOTE: QUEUE_CLIP_COPY_LOW exists for bulk/background jobs (e.g. archive
    // re-clip, batch export). The API does not yet expose a `low_priority` flag
    // but the queue is wired and consumed by Copy + Export worker pools.
    let (queue, job_type, pool_type) = if needs_transcode {
        (QUEUE_CLIP_TRANSCODE, "clip_transcode", "cpu")
    } else if high_priority {
        (QUEUE_CLIP_COPY_HIGH, "clip_copy", "copy")
    } else {
        (QUEUE_CLIP_COPY_NORMAL, "clip_copy", "copy")
    };

    let job_id = Uuid::new_v4();
    let priority_str = if high_priority { "high" } else { "normal" };
    let output_key = format!("org/{}/clips/{}/output.mp4", organization_id, clip_id);

    // Build a JobEnvelope-shaped JSON — this is what the worker's queue consumer
    // deserializes as `JobEnvelope`. The `payload` field is the inner job-type-specific
    // struct (ClipCopyPayload or ClipTranscodePayload).
    //
    // Shape must match clippingtool-worker/src/jobs/types.rs::JobEnvelope exactly:
    //   job_id, organization_id, job_type, attempts, max_retries, enqueued_at, payload
    let clip_payload = serde_json::json!({
        "clip_id":            clip_id,
        "organization_id":    organization_id,
        "segment_paths":      segment_paths,
        "start_offset_secs":  start_offset_secs,
        "end_offset_secs":    end_offset_secs,
        "duration_secs":      duration_secs,
        "has_archived_segments": has_archived,
        "generate_thumbnail": true,
        "priority":           priority_str,
        "output_key":         output_key,
    });

    let trace_id = format!("ct-{}", uuid::Uuid::new_v4());
    let job_body = serde_json::json!({
        "job_id":          job_id,
        "organization_id": organization_id,
        "job_type":        job_type,
        "attempts":        0,
        "max_retries":     3u32,
        "trace_id":        trace_id,
        "enqueued_at":     chrono::Utc::now().to_rfc3339(),
        "payload":         clip_payload,
    });

    let job_str = serde_json::to_string(&job_body)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("job serialize: {}", e)))?;

    // LPUSH + BLPOP = LIFO (stack) — newest job is processed first with retry
    state.enqueue_job_with_retry(queue, &job_str)
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!("redis enqueue with retry: {}", e)))?;

    let priority_val = if high_priority { "high" } else { "normal" };
    let db_queue_name = queue.strip_prefix("ct:queue:").unwrap_or(queue);

    // Persist job record for audit, status polling, and dead-letter tracking
    sqlx::query(
        r#"
        INSERT INTO processing_jobs
            (id, clip_id, organization_id, job_type, payload, status,
             queue_name, worker_pool_type, priority, enqueued_at)
        VALUES ($1, $2, $3, $4, $5, 'pending', $6, $7, $8, NOW())
        "#
    )
    .bind(job_id)
    .bind(clip_id)
    .bind(organization_id)
    .bind(job_type)
    .bind(&clip_payload)
    .bind(db_queue_name)
    .bind(pool_type)
    .bind(priority_val)
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    tracing::info!(
        user_id    = %user_id,
        org_id     = %organization_id,
        clip_id    = %clip_id,
        job_id     = %job_id,
        queue      = queue,
        pool       = pool_type,
        segments   = segment_paths_len_hint(&clip_payload),
        archived   = has_archived,
        "clip job enqueued"
    );

    Ok(())
}

/// Extract segment count from job body for tracing (avoids re-borrowing Vec).
fn segment_paths_len_hint(job_body: &serde_json::Value) -> usize {
    job_body["segment_paths"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(0)
}

// ── Internal: POST /v1/internal/clips/:id/complete ───────────────────────────
//
// Called by the FFmpeg worker after a clip_copy or clip_transcode job succeeds:
//   1. Uploads output.mp4 to R2 at `output_key`.
//   2. POSTs this endpoint with the final R2 key and the processing_jobs row id.
//
// Auth: Bearer WORKER_API_TOKEN (not a Supabase JWT).
// The internal_router() is mounted outside the JWT middleware in router.rs.

/// Body sent by the worker on successful job completion.
#[derive(Deserialize)]
struct InternalClipCompleteBody {
    /// R2 object key of the uploaded clip (e.g. `org/<id>/clips/<id>/output.mp4`).
    output_key: String,
    /// The `processing_jobs.id` UUID for this job — used to mark the job row.
    job_id: uuid::Uuid,
    /// Size of the uploaded R2 object in bytes.
    /// Used to populate `clips.storage_bytes` for billing / storage quota.
    /// Set to 0 if the worker could not determine the size.
    #[serde(default)]
    storage_bytes: i64,
}

async fn internal_complete_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(clip_id): Path<uuid::Uuid>,
    Json(body): Json<InternalClipCompleteBody>,
) -> Result<axum::http::StatusCode, AppError> {
    // Validate worker API token using constant-time comparison to prevent
    // timing side-channel attacks that could leak the token length/value.
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !constant_time_eq(token.as_bytes(), state.config.worker_api_token.as_bytes()) {
        return Err(AppError::Forbidden);
    }

    // Mark clip as ready, record output key and storage size
    let affected = sqlx::query!(
        r#"
        UPDATE clips
        SET    status        = 'ready',
               output_key    = $2,
               storage_bytes = $3,
               updated_at    = NOW()
        WHERE  id            = $1
          AND  deleted_at    IS NULL
        "#,
        clip_id,
        body.output_key,
        body.storage_bytes,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        tracing::warn!(clip_id = %clip_id, "internal_complete: clip not found or already deleted");
    }

    // Mark processing job as completed
    sqlx::query!(
        r#"
        UPDATE processing_jobs
        SET    status       = 'completed',
               completed_at = NOW()
        WHERE  id = $1
        "#,
        body.job_id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    // Emit event so SSE / usage metering can react.
    // organization_id is not in the internal body (worker doesn't know it) —
    // look it up from the clips table we just updated.
    let org_id: Option<uuid::Uuid> = sqlx::query_scalar!(
        "SELECT organization_id FROM clips WHERE id = $1",
        clip_id,
    )
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();

    if let Some(organization_id) = org_id {
        let _ = state.event_bus.publish(crate::events::DomainEvent::ClipReady {
            clip_id,
            organization_id,
            output_key: body.output_key.clone(),
            size_bytes: 0, // actual size not tracked at callback time; Phase 2
        });
    }

    tracing::info!(
        clip_id    = %clip_id,
        job_id     = %body.job_id,
        output_key = %body.output_key,
        "clip marked ready by worker"
    );

    Ok(axum::http::StatusCode::NO_CONTENT)
}

// ── Internal: POST /v1/internal/clips/:id/failed ─────────────────────────────

/// Body sent by the worker on job failure.
#[derive(Deserialize)]
struct InternalClipFailedBody {
    /// Human-readable error from FFmpeg or R2 upload.
    error_message: String,
    /// The `processing_jobs.id` UUID for this job.
    job_id: uuid::Uuid,
}

async fn internal_failed_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(clip_id): Path<uuid::Uuid>,
    Json(body): Json<InternalClipFailedBody>,
) -> Result<axum::http::StatusCode, AppError> {
    // Validate worker API token — constant-time to prevent timing attacks.
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !constant_time_eq(token.as_bytes(), state.config.worker_api_token.as_bytes()) {
        return Err(AppError::Forbidden);
    }

    // Mark clip as failed
    sqlx::query!(
        r#"
        UPDATE clips
        SET    status     = 'failed',
               updated_at = NOW()
        WHERE  id         = $1
          AND  deleted_at IS NULL
        "#,
        clip_id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    // Mark processing job as failed with error detail
    sqlx::query!(
        r#"
        UPDATE processing_jobs
        SET    status        = 'failed',
               error_message = $2,
               completed_at  = NOW()
        WHERE  id = $1
        "#,
        body.job_id,
        body.error_message,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    tracing::warn!(
        clip_id       = %clip_id,
        job_id        = %body.job_id,
        error_message = %body.error_message,
        "clip marked failed by worker"
    );

    Ok(axum::http::StatusCode::NO_CONTENT)
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Timing-safe byte-slice comparison.
///
/// Uses `subtle::ConstantTimeEq` so the comparison takes the same time
/// regardless of where (or whether) the bytes differ. This prevents an
/// attacker from learning the expected token value via timing measurements.
///
/// Returns `true` only when both slices have identical length AND contents.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    // Length check first — must be done in constant time as well.
    // `subtle::Choice` collapses to a single masked boolean.
    if a.len() != b.len() {
        // Deliberately compare dummy slices of the same length to consume
        // a constant amount of time even on length mismatch.
        let dummy = vec![0u8; b.len()];
        let _ = dummy.as_slice().ct_eq(b);
        return false;
    }
    bool::from(a.ct_eq(b))
}
