//! HTTP handlers for the streams (channels) domain.
//!
//! Routes:
//!   GET    /v1/streams                  — list streams for the org
//!   POST   /v1/streams                  — create a new stream (+ quota check)
//!   GET    /v1/streams/:id              — get a single stream
//!   PATCH  /v1/streams/:id              — update stream name
//!   DELETE /v1/streams/:id              — soft-delete stream
//!   POST   /v1/streams/:id/start        — desired_state = 'live'
//!   POST   /v1/streams/:id/stop         — desired_state = 'stopped'
//!   POST   /v1/streams/:id/rotate-key   — rotate stream key

use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::{
    auth::{
        middleware::AuthUser,
        rbac::{require_role, OrgRole},
    },
    errors::AppError,
    infrastructure::AppState,
    validation::{validate, CreateStreamInput, UpdateStreamInput},
};

/// Mount streams routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/",                          get(list_handler).post(create_handler))
        .route("/:id",                       get(get_handler).patch(update_handler).delete(delete_handler))
        .route("/:id/start",                 post(start_handler))
        .route("/:id/stop",                  post(stop_handler))
        .route("/:id/rotate-key",            post(rotate_key_handler))
        // Restream destinations — link/unlink/list destinations for a stream
        .route("/:id/destinations",          get(list_destinations_handler).post(add_destination_handler))
        .route("/:id/destinations/:dest_id", axum::routing::delete(remove_destination_handler))
}

// ── Query params ──────────────────────────────────────────────────────────────

/// Cursor-based pagination for stream list.
///
/// `cursor` is the `created_at` timestamp of the last item on the previous page
/// (ISO 8601 / RFC 3339). On the first page, omit it. The response includes a
/// `next_cursor` field; pass it as `cursor` to fetch the next page. When
/// `next_cursor` is null, there are no more pages.
///
/// This replaces OFFSET pagination which is O(n) at large pages and returns
/// inconsistent results under concurrent inserts.
#[derive(Deserialize)]
struct ListQuery {
    organization_id: Uuid,
    #[serde(default = "default_limit")]
    limit: i64,
    /// Opaque cursor: ISO 8601 timestamp of the last seen `created_at`.
    cursor: Option<chrono::DateTime<chrono::Utc>>,
}

fn default_limit() -> i64 { 50 }

// ── GET /v1/streams?organization_id=… ────────────────────────────────────────

async fn list_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Clamp limit to [1, 200] to prevent abuse
    let limit = q.limit.clamp(1, 200);

    // Verify the caller is a member of the requested org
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

    // Cursor-based: fetch limit+1 rows so we can detect whether a next page exists.
    // When cursor is provided, only return rows with created_at < cursor (older than).
    let rows = sqlx::query!(
        r#"
        SELECT id, name, actual_state, desired_state, stream_key,
               ingest_url, srt_ingest_url, playback_url,
               active_media_node_id, last_error,
               live_started_at, created_at, updated_at
        FROM   streams
        WHERE  organization_id = $1
          AND  deleted_at IS NULL
          AND  ($3::timestamptz IS NULL OR created_at < $3)
        ORDER  BY created_at DESC
        LIMIT  $2
        "#,
        q.organization_id,
        limit + 1,   // +1 to detect next page
        q.cursor,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    // If we got limit+1 rows, there is a next page.
    let has_more = rows.len() as i64 > limit;
    let rows = if has_more { &rows[..limit as usize] } else { &rows[..] };

    // The next cursor is the created_at of the last item returned.
    let next_cursor = if has_more {
        rows.last().map(|r| r.created_at)
    } else {
        None
    };

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":                     r.id,
        "name":                   r.name,
        // actual_state is the authoritative runtime status
        "status":                 r.actual_state,
        "desired_state":          r.desired_state,
        // Mask the stream key — return only a hint (first 8 chars + ****)
        "stream_key_hint":        super::service::StreamsService::mask_stream_key(&r.stream_key),
        "ingest_url":             r.ingest_url,
        "srt_ingest_url":         r.srt_ingest_url,
        "playback_url":           r.playback_url,
        "active_media_node_id":   r.active_media_node_id,
        "last_error":             r.last_error,
        "live_started_at":        r.live_started_at,
        "created_at":             r.created_at,
        "updated_at":             r.updated_at,
    })).collect();

    Ok(Json(json!({
        "data":        data,
        "limit":       limit,
        "has_more":    has_more,
        "next_cursor": next_cursor,
    })))
}

// ── POST /v1/streams ──────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct CreateStreamBody {
    organization_id:   Uuid,
    preferred_region:  Option<String>,
    enable_recording:  Option<bool>,
    #[serde(flatten)]
    input: CreateStreamInput,
}

async fn create_handler(
    State(state): State<AppState>,
    user: AuthUser,
    headers: axum::http::HeaderMap,
    Json(body): Json<CreateStreamBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    validate(&body.input)?;

    // Require administrator or owner to create streams
    require_role(&state.db, user.id, body.organization_id, OrgRole::Administrator).await?;

    // Quota enforcement delegated to service layer (testable independently of HTTP)
    let svc = super::service::StreamsService::new(state.db.clone());
    svc.check_stream_quota(body.organization_id).await?;

    // Generate a cryptographically random stream key via service layer
    let stream_key = super::service::StreamsService::generate_stream_key();

    // Insert stream record first (orchestrator updates it with node assignment)
    let row = sqlx::query!(
        r#"
        INSERT INTO streams
            (organization_id, name, stream_key, status, desired_state, actual_state, created_by)
        VALUES ($1, $2, $3, 'stopped', 'stopped', 'stopped', $4)
        RETURNING id, name, actual_state, created_at
        "#,
        body.organization_id,
        body.input.name,
        stream_key,
        user.id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    // Extract broadcaster geo hint from Cloudflare's CF-IPCountry header.
    // This is a 2-char ISO country code set by Cloudflare on every request.
    // It is used for geo proximity scoring in the placement scheduler.
    // We never trust this for security decisions — it's a placement hint only.
    let broadcaster_country = headers
        .get("CF-IPCountry")
        .or_else(|| headers.get("cf-ipcountry"))
        .and_then(|v| v.to_str().ok())
        .filter(|c| c.len() == 2 && c != &"T1") // T1 = Tor exit node
        .map(|c| c.to_uppercase());

    if let Some(ref country) = broadcaster_country {
        tracing::debug!(
            user_id = %user.id,
            org_id  = %body.organization_id,
            country = %country,
            "stream create: extracted broadcaster country from CF-IPCountry"
        );
    }

    // Place stream on a media node via the orchestrator
    use crate::media_orchestrator::CreateStreamRequest;
    let orch_result = state.orchestrator.create_stream(CreateStreamRequest {
        stream_id:           row.id,
        organization_id:     body.organization_id,
        name:                body.input.name.clone(),
        stream_key:          stream_key.clone(),
        preferred_region:    body.preferred_region
            .or_else(|| Some(state.config.default_region.clone())),
        required_provider:   None,
        enable_recording:    body.enable_recording.unwrap_or(true),
        broadcaster_country,
        broadcaster_lat:     None, // Phase 2: IP geolocation service
        broadcaster_lon:     None,
    })
    .await
    .map_err(|e| {
        tracing::error!(
            stream_id = %row.id,
            error     = %e,
            "orchestrator: failed to place stream"
        );
        AppError::NoAvailableMediaNode
    })?;

    tracing::info!(
        user_id   = %user.id,
        org_id    = %body.organization_id,
        stream_id = %row.id,
        node_id   = %orch_result.node_id,
        node      = %orch_result.node_name,
        "stream created and placed on media node"
    );

    Ok(Json(json!({
        "id":              row.id,
        "name":            row.name,
        "status":          "provisioning",
        "node_id":         orch_result.node_id,
        "node_name":       orch_result.node_name,
        // All ingest URLs revealed once at creation. Client stores them.
        // Subsequent GETs return only the hint (first 8 chars + ****).
        "stream_key":      stream_key,       // revealed ONCE — store this
        "ingest_url":      orch_result.ingest_url,   // RTMP
        "srt_ingest_url":  orch_result.srt_ingest_url, // SRT (null if not supported)
        "playback_url":    orch_result.playback_url, // HLS
        "created_at":      row.created_at,
    })))
}

// ── GET /v1/streams/:id ───────────────────────────────────────────────────────

async fn get_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT s.id, s.name, s.actual_state, s.desired_state, s.stream_key,
               s.organization_id, s.ingest_url, s.playback_url, s.active_media_node_id,
               s.last_error, s.created_at, s.updated_at
        FROM   streams s
        JOIN   memberships m ON m.organization_id = s.organization_id
        WHERE  s.id = $1
          AND  m.user_id = $2
          AND  s.deleted_at IS NULL
        "#,
        id,
        user.id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("stream not found".into()))?;

    Ok(Json(json!({
        "id":                 row.id,
        "name":               row.name,
        "status":             row.actual_state,
        "desired_state":      row.desired_state,
        "organization_id":    row.organization_id,
        "active_media_node_id": row.active_media_node_id,
        "ingest_url":         row.ingest_url,
        "playback_url":       row.playback_url,
        "last_error":         row.last_error,
        "stream_key_hint":    super::service::StreamsService::mask_stream_key(&row.stream_key),
        "created_at":         row.created_at,
        "updated_at":         row.updated_at,
    })))
}

// ── PATCH /v1/streams/:id ─────────────────────────────────────────────────────

async fn update_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateStreamInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    validate(&body)?;

    let row = sqlx::query!(
        r#"
        UPDATE streams s
        SET    name       = $3,
               updated_at = NOW()
        FROM   memberships m
        WHERE  s.id              = $1
          AND  m.organization_id = s.organization_id
          AND  m.user_id         = $2
          AND  s.deleted_at IS NULL
        RETURNING s.id, s.name, s.actual_state, s.updated_at
        "#,
        id,
        user.id,
        body.name,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("stream not found".into()))?;

    Ok(Json(json!({
        "id":         row.id,
        "name":       row.name,
        "status":     row.actual_state,
        "updated_at": row.updated_at,
    })))
}

// ── DELETE /v1/streams/:id ────────────────────────────────────────────────────

async fn delete_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Look up org_id + node assignment for this stream
    let row = sqlx::query!(
        r#"
        SELECT organization_id, active_media_node_id, stream_key
        FROM   streams
        WHERE  id = $1 AND deleted_at IS NULL
        "#,
        id
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("stream not found".into()))?;

    require_role(&state.db, user.id, row.organization_id, OrgRole::Administrator).await?;

    // Ask orchestrator to stop the stream on the media node (desired_state = stopped)
    if let Some(node_id) = row.active_media_node_id {
        use crate::media_orchestrator::DeleteStreamRequest;
        state.orchestrator.delete_stream(DeleteStreamRequest {
            stream_id:  id,
            stream_key: row.stream_key.clone(),
            node_id,
        })
        .await
        .map_err(|e| {
            tracing::error!(stream_id = %id, error = %e, "orchestrator: delete_stream failed");
            AppError::Internal(e)
        })?;
    }

    // Soft-delete the stream record
    let affected = sqlx::query!(
        "UPDATE streams SET deleted_at = NOW(), desired_state = 'stopped', updated_at = NOW()
         WHERE id = $1 AND deleted_at IS NULL",
        id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        return Err(AppError::NotFound("stream not found".into()));
    }

    // Emit domain event
    let _ = state.event_bus.publish(crate::events::DomainEvent::StreamDeleted {
        stream_id:       id,
        organization_id: row.organization_id,
    });

    tracing::info!(user_id = %user.id, stream_id = %id, "stream deleted");

    Ok(Json(json!({ "deleted": true })))
}

// ── POST /v1/streams/:id/start ────────────────────────────────────────────────

/// Set desired_state = 'live'.
///
/// The reconciler detects the drift between desired_state and actual_state
/// and instructs the media node to start streaming.
/// This is a non-blocking operation — the client polls GET /v1/streams/:id
/// or subscribes to WebSocket/SSE for state transitions.
async fn start_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        "SELECT organization_id, actual_state, desired_state FROM streams
         WHERE id = $1 AND deleted_at IS NULL",
        id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("stream not found".into()))?;

    require_role(&state.db, user.id, row.organization_id, OrgRole::Administrator).await?;

    // Idempotent: if already desired live, return current state
    if row.desired_state == "live" {
        return Ok(Json(json!({
            "id":            id,
            "desired_state": "live",
            "actual_state":  row.actual_state,
            "message":       "stream already set to start",
        })));
    }

    sqlx::query!(
        "UPDATE streams SET desired_state = 'live', updated_at = NOW()
         WHERE id = $1",
        id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    // Emit event so the reconciler wakes up sooner (if it subscribes)
    let _ = state.event_bus.publish(crate::events::DomainEvent::StreamStartRequested {
        stream_id:       id,
        organization_id: row.organization_id,
    });

    tracing::info!(
        user_id   = %user.id,
        stream_id = %id,
        "stream start requested (desired_state = live)"
    );

    Ok(Json(json!({
        "id":            id,
        "desired_state": "live",
        "actual_state":  row.actual_state,
        "message":       "stream start requested — reconciler will activate the stream",
    })))
}

// ── POST /v1/streams/:id/stop ─────────────────────────────────────────────────

/// Set desired_state = 'stopped'.
///
/// The reconciler detects drift and instructs the media node to stop streaming.
/// In-flight RTMP clients are disconnected when the node acts on the instruction.
async fn stop_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        "SELECT organization_id, actual_state, desired_state, active_media_node_id, stream_key
         FROM streams WHERE id = $1 AND deleted_at IS NULL",
        id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("stream not found".into()))?;

    require_role(&state.db, user.id, row.organization_id, OrgRole::Administrator).await?;

    // Idempotent: if already desired stopped, return current state
    if row.desired_state == "stopped" {
        return Ok(Json(json!({
            "id":            id,
            "desired_state": "stopped",
            "actual_state":  row.actual_state,
            "message":       "stream already set to stop",
        })));
    }

    // Ask orchestrator to stop immediately on the node (best-effort).
    // Even if this fails, the reconciler will clean up in the next cycle.
    if let Some(node_id) = row.active_media_node_id {
        use crate::media_orchestrator::DeleteStreamRequest;
        if let Err(e) = state.orchestrator.delete_stream(DeleteStreamRequest {
            stream_id:  id,
            stream_key: row.stream_key.clone(),
            node_id,
        })
        .await
        {
            tracing::warn!(
                stream_id = %id,
                error     = %e,
                "stop: orchestrator delete_stream failed — reconciler will clean up"
            );
        }
    }

    // Write desired_state regardless of orchestrator result
    sqlx::query!(
        "UPDATE streams SET desired_state = 'stopped', updated_at = NOW()
         WHERE id = $1",
        id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    let _ = state.event_bus.publish(crate::events::DomainEvent::StreamStopRequested {
        stream_id:       id,
        organization_id: row.organization_id,
    });

    tracing::info!(
        user_id   = %user.id,
        stream_id = %id,
        "stream stop requested (desired_state = stopped)"
    );

    Ok(Json(json!({
        "id":            id,
        "desired_state": "stopped",
        "actual_state":  row.actual_state,
        "message":       "stream stop requested",
    })))
}

// ── POST /v1/streams/:id/rotate-key ──────────────────────────────────────────

/// Rotate or manually set the RTMP/SRT stream key.
///
/// Body (JSON, optional):
///   `{ "stream_key": "my-custom-key" }` — use a specific key value.
///   Omit body (or omit the field) — generate a new cryptographically random key.
///
/// Steps:
///   1. Load the current stream + node assignment.
///   2. Use the provided key or generate a new random one.
///   3. Validate: key must be 8–128 chars, alphanumeric/hyphen/underscore only.
///   4. Update the DB with the new key and new ingest URLs.
///   5. Register the new path on MediaMTX.
///   6. Remove the old path from MediaMTX (disconnects active encoder).
///
/// After rotation, the old key is immediately invalid. Any active encoder
/// using the old key will be disconnected.
#[derive(serde::Deserialize, Default)]
struct RotateKeyBody {
    /// Optional custom stream key. If absent, a random key is generated.
    stream_key: Option<String>,
}

async fn rotate_key_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    body: Option<Json<RotateKeyBody>>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Load stream + node assignment in one query
    let row = sqlx::query!(
        r#"
        SELECT s.organization_id,
               s.stream_key            AS old_key,
               s.active_media_node_id,
               s.desired_state,
               s.enable_recording,
               n.provider              AS "provider?",
               n.api_base_url          AS "api_base_url?",
               n.rtmp_port             AS "rtmp_port?",
               n.hls_port              AS "hls_port?",
               n.srt_port              AS "srt_port?",
               n.hostname              AS "hostname?"
        FROM   streams s
        LEFT   JOIN media_nodes n ON n.id = s.active_media_node_id
        WHERE  s.id = $1 AND s.deleted_at IS NULL
        "#,
        id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("stream not found".into()))?;

    require_role(&state.db, user.id, row.organization_id, OrgRole::Administrator).await?;

    // Use provided key or generate a new random one
    let new_key = match body.and_then(|b| b.0.stream_key).filter(|k| !k.is_empty()) {
        Some(custom) => {
            // Validate: 8–128 chars, alphanumeric / hyphen / underscore only.
            // This keeps keys safe to embed in RTMP URLs and MediaMTX path names.
            if custom.len() < 8 || custom.len() > 128 {
                return Err(AppError::Validation(
                    "stream_key must be 8–128 characters".into()
                ));
            }
            if !custom.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
                return Err(AppError::Validation(
                    "stream_key may only contain letters, numbers, hyphens, and underscores".into()
                ));
            }
            // Reject if this key is already in use by a different stream in the same org
            let conflict: bool = sqlx::query_scalar!(
                r#"SELECT EXISTS(
                    SELECT 1 FROM streams
                    WHERE stream_key = $1 AND id != $2 AND deleted_at IS NULL
                )"#,
                custom,
                id,
            )
            .fetch_one(&state.db)
            .await
            .map_err(AppError::Database)?
            .unwrap_or(false);
            if conflict {
                return Err(AppError::Validation(
                    "that stream key is already in use by another channel".into()
                ));
            }
            custom
        }
        None => {
            // Generate a cryptographically random 32-char URL-safe key
            use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
            let key_bytes: [u8; 24] = rand::random();
            URL_SAFE_NO_PAD.encode(key_bytes)
        }
    };

    // Build new ingest URLs if a node is assigned
    let (new_rtmp_url, new_srt_url) = if let Some(ref api_url) = row.api_base_url {
        use crate::media_orchestrator::providers::{ProviderConfig, build_provider,
                                                    CreateStreamCommand, ProviderType,
                                                    DeleteStreamCommand};
        let api_url_str = api_url.to_string();
        // Use row.hostname (media_nodes.hostname) — the public-facing address for broadcasters.
        // Do NOT use extract_host(api_base_url) — api_base_url is the Docker-internal hostname.
        // hostname/ports are Option from the LEFT JOIN nullable columns.
        let hostname = row.hostname.clone().unwrap_or_else(|| "localhost".to_string());
        let srt_port = row.srt_port.unwrap_or(8890) as u16;
        let node_token = if state.config.node_api_token.is_empty() {
            None
        } else {
            Some(state.config.node_api_token.clone())
        };
        let config = ProviderConfig {
            api_base_url: api_url_str.clone(),
            api_token:    node_token,
            rtmp_host:    hostname.clone(),
            rtmp_port:    row.rtmp_port.unwrap_or(1935) as u16,
            hls_host:     hostname,
            hls_port:     row.hls_port.unwrap_or(8888) as u16,
            srt_port,
        };
        let provider_type = match row.provider.as_deref().unwrap_or("mediamtx") {
            "antmedia" => ProviderType::AntMedia,
            _          => ProviderType::MediaMtx,
        };
        let provider = build_provider(&provider_type, config.clone());

        // Register new path on MediaMTX FIRST (before removing old path).
        // This minimises the window where neither key works.
        if let Err(e) = provider.create_stream(CreateStreamCommand {
            stream_id:        id,
            organization_id:  row.organization_id,
            name:             "rotated".into(),
            stream_key:       new_key.clone(),
            max_bitrate_kbps: None,
            enable_recording: row.enable_recording,
            forward_to:       vec![],
        }).await {
            tracing::warn!(
                stream_id = %id,
                error = %e,
                "rotate_key: failed to register new path on MediaMTX"
            );
            // Don't abort — the reconciler will clean up on the next cycle
        }

        // Remove the old path — this disconnects any encoder using the old key
        if let Err(e) = provider.delete_stream(DeleteStreamCommand {
            stream_id:  id,
            stream_key: row.old_key.clone(),
        }).await {
            tracing::warn!(
                stream_id = %id,
                error = %e,
                "rotate_key: failed to remove old path from MediaMTX — old key may still work briefly"
            );
        }

        (config.rtmp_ingest_url(&new_key), Some(config.srt_ingest_url(&new_key)))
    } else {
        // No node assigned yet — just rotate the key in the DB
        (format!("rtmp://<node-not-assigned>:1935/live/{}", new_key), None)
    };

    // Update DB: new key + new ingest URLs atomically
    let affected = sqlx::query!(
        r#"
        UPDATE streams
        SET    stream_key      = $2,
               ingest_url      = $3,
               srt_ingest_url  = $4,
               updated_at      = NOW()
        WHERE  id = $1 AND deleted_at IS NULL
        "#,
        id,
        new_key,
        new_rtmp_url,
        new_srt_url,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        return Err(AppError::NotFound("stream not found".into()));
    }

    tracing::info!(user_id = %user.id, stream_id = %id, "stream key rotated");

    // Return the full new key and new ingest URLs — this is the ONE moment they are revealed
    Ok(Json(json!({
        "stream_key":     new_key,
        "ingest_url":     new_rtmp_url,
        "srt_ingest_url": new_srt_url,
        "message":        "Stream key rotated. Update your encoder immediately. \
                           Any active encoder using the old key has been disconnected.",
    })))
}

// ── GET /v1/streams/:id/destinations ─────────────────────────────────────────
//
// List the destinations linked to this stream for live restreaming.

async fn list_destinations_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Verify the caller has access to this stream
    let org_id: Option<Uuid> = sqlx::query_scalar!(
        "SELECT organization_id FROM streams WHERE id = $1 AND deleted_at IS NULL", id
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    let org_id = org_id.ok_or_else(|| AppError::NotFound("stream not found".into()))?;

    let is_member = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM memberships WHERE user_id=$1 AND organization_id=$2)",
        user.id, org_id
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
        SELECT sd.id, sd.destination_id, sd.enabled, sd.created_at,
               d.name AS dest_name, d.platform, d.status AS dest_status
        FROM   stream_destinations sd
        JOIN   destinations d ON d.id = sd.destination_id
        WHERE  sd.stream_id = $1
          AND  d.deleted_at IS NULL
        ORDER  BY sd.created_at ASC
        "#,
        id,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":             r.id,
        "destination_id": r.destination_id,
        "name":           r.dest_name,
        "platform":       r.platform,
        "status":         r.dest_status,
        "enabled":        r.enabled,
        "created_at":     r.created_at,
    })).collect();

    Ok(Json(json!({ "data": data })))
}

// ── POST /v1/streams/:id/destinations ────────────────────────────────────────
//
// Link a destination to a stream for live restreaming.

#[derive(serde::Deserialize)]
struct AddDestinationBody {
    destination_id: Uuid,
}

async fn add_destination_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<AddDestinationBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Verify stream exists + get org
    let org_id: Option<Uuid> = sqlx::query_scalar!(
        "SELECT organization_id FROM streams WHERE id = $1 AND deleted_at IS NULL", id
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    let org_id = org_id.ok_or_else(|| AppError::NotFound("stream not found".into()))?;

    require_role(&state.db, user.id, org_id, OrgRole::Administrator).await?;

    // Verify the destination belongs to the same org
    let dest_org: Option<Uuid> = sqlx::query_scalar!(
        "SELECT organization_id FROM destinations WHERE id = $1 AND deleted_at IS NULL",
        body.destination_id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    let dest_org = dest_org.ok_or_else(|| AppError::NotFound("destination not found".into()))?;
    if dest_org != org_id {
        return Err(AppError::Forbidden);
    }

    let row = sqlx::query!(
        r#"
        INSERT INTO stream_destinations (stream_id, destination_id, enabled)
        VALUES ($1, $2, true)
        ON CONFLICT (stream_id, destination_id) DO UPDATE SET enabled = true
        RETURNING id, destination_id, enabled, created_at
        "#,
        id,
        body.destination_id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    tracing::info!(
        user_id        = %user.id,
        stream_id      = %id,
        destination_id = %body.destination_id,
        "stream destination linked"
    );

    // If stream is live, update MediaMTX forward configuration immediately
    let live_info: Option<(String, String)> = sqlx::query_as(
        "SELECT stream_key, actual_state FROM streams WHERE id = $1 AND deleted_at IS NULL"
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    if let Some((skey, actual_state)) = live_info {
        if actual_state == "live" {
            let state2 = state.clone();
            tokio::spawn(async move {
                if let Err(e) = crate::media_nodes::handlers::trigger_restream(&state2, id, &skey).await {
                    tracing::warn!(stream_id = %id, error = %e, "restream trigger on link destination failed");
                }
            });
        }
    }

    Ok(Json(json!({
        "id":             row.id,
        "stream_id":      id,
        "destination_id": row.destination_id,
        "enabled":        row.enabled,
        "created_at":     row.created_at,
    })))
}

// ── DELETE /v1/streams/:id/destinations/:dest_id ─────────────────────────────
//
// Unlink a destination from a stream.

async fn remove_destination_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path((stream_id, dest_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Verify stream exists + get org
    let org_id: Option<Uuid> = sqlx::query_scalar!(
        "SELECT organization_id FROM streams WHERE id = $1 AND deleted_at IS NULL", stream_id
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    let org_id = org_id.ok_or_else(|| AppError::NotFound("stream not found".into()))?;

    require_role(&state.db, user.id, org_id, OrgRole::Administrator).await?;

    let affected = sqlx::query!(
        "DELETE FROM stream_destinations WHERE stream_id = $1 AND destination_id = $2",
        stream_id,
        dest_id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        return Err(AppError::NotFound("stream destination link not found".into()));
    }

    tracing::info!(
        user_id   = %user.id,
        stream_id = %stream_id,
        dest_id   = %dest_id,
        "stream destination unlinked"
    );

    // If stream is live, update MediaMTX forward configuration
    let live_info: Option<(String, String)> = sqlx::query_as(
        "SELECT stream_key, actual_state FROM streams WHERE id = $1 AND deleted_at IS NULL"
    )
    .bind(stream_id)
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    if let Some((skey, actual_state)) = live_info {
        if actual_state == "live" {
            let state2 = state.clone();
            tokio::spawn(async move {
                if let Err(e) = crate::media_nodes::handlers::trigger_restream(&state2, stream_id, &skey).await {
                    tracing::warn!(stream_id = %stream_id, error = %e, "restream trigger on unlink destination failed");
                }
            });
        }
    }

    Ok(Json(json!({ "deleted": true })))
}
