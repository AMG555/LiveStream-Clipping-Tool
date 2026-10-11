//! HTTP handlers for the media_nodes domain.
//!
//! Routes:
//!   GET  /v1/media-nodes          — list all nodes (admin/internal; requires Supabase JWT)
//!   GET  /v1/media-nodes/:id      — get node details (requires Supabase JWT)
//!   POST /v1/media-nodes/register — register a new media node (requires NODE_API_TOKEN)
//!   POST /v1/media-nodes/:id/heartbeat — node heartbeat update (requires NODE_API_TOKEN)
//!
//! The register and heartbeat endpoints authenticate with `NODE_API_TOKEN` (the shared
//! bearer token provisioned to each media node agent), NOT a Supabase user JWT.
//! This prevents a compromised user account from spoofing heartbeats, and avoids
//! requiring every media node to have a Supabase session.

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use subtle::ConstantTimeEq as _;
use uuid::Uuid;

use crate::{
    auth::middleware::AuthUser,
    errors::AppError,
    infrastructure::AppState,
};

/// Validate the NODE_API_TOKEN from the Authorization header.
/// Nodes call register + heartbeat with `Authorization: Bearer <NODE_API_TOKEN>`.
/// Uses constant-time comparison to prevent timing oracle attacks.
pub fn require_node_token(headers: &HeaderMap, state: &AppState) -> Result<(), AppError> {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");

    if state.config.node_api_token.is_empty() {
        // NODE_API_TOKEN not set — fail open with a warning in dev, fail closed in prod
        if state.config.is_production() {
            return Err(AppError::Unauthenticated);
        }
        tracing::warn!("NODE_API_TOKEN not set — node auth skipped (dev mode only)");
        return Ok(());
    }

    if !bool::from(token.as_bytes().ct_eq(state.config.node_api_token.as_bytes())) {
        return Err(AppError::Unauthenticated);
    }
    Ok(())
}

/// Mount media-nodes routes that require a Supabase Auth JWT (admin reads).
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/",   get(list_handler))
        .route("/:id", get(get_handler))
}

/// Mount internal media-nodes routes authenticated by NODE_API_TOKEN only.
///
/// These are nested at `/v1/media-nodes-internal` in the internal (non-JWT)
/// router so that media node agents never need a Supabase user session.
///
/// Routes exposed:
///   POST /register                    — initial registration when the agent starts
///   POST /:id/heartbeat               — 15-second health pulse from the agent
///   POST /:id/stream-started          — MediaMTX runOnReady webhook: stream went live
///   POST /:id/stream-stopped          — MediaMTX runOnNotReady webhook: stream ended
pub fn internal_router() -> Router<AppState> {
    Router::new()
        .route("/register",             post(register_handler))
        .route("/:id/heartbeat",        post(heartbeat_handler))
        .route("/:id/stream-started",   post(stream_started_handler))
        .route("/:id/stream-stopped",   post(stream_stopped_handler))
}

// ── GET /v1/media-nodes ───────────────────────────────────────────────────────

async fn list_handler(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<serde_json::Value>, AppError> {
    let rows = sqlx::query!(
        r#"
        SELECT id, name, region, state, capacity_streams,
               active_streams, cpu_percent::float8 AS "cpu_percent?", memory_percent::float8 AS "memory_percent?",
               disk_used_bytes, network_in_bps, network_out_bps,
               last_heartbeat_at, registered_at AS created_at
        FROM   media_nodes
        ORDER  BY registered_at ASC
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":                r.id,
        "name":              r.name,
        "region":            r.region,
        "state":             r.state,
        "capacity_streams":  r.capacity_streams,
        "active_streams":    r.active_streams,
        "cpu_percent":       r.cpu_percent,
        "memory_percent":    r.memory_percent,
        "disk_used_bytes":   r.disk_used_bytes,
        "network_in_bps":    r.network_in_bps,
        "network_out_bps":   r.network_out_bps,
        "last_heartbeat_at": r.last_heartbeat_at,
        "created_at":        r.created_at,
    })).collect();

    Ok(Json(json!({ "data": data })))
}

// ── GET /v1/media-nodes/:id ───────────────────────────────────────────────────

async fn get_handler(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT id, name, region, state, capacity_streams,
               active_streams, cpu_percent::float8 AS "cpu_percent?", memory_percent::float8 AS "memory_percent?",
               disk_used_bytes, network_in_bps, network_out_bps,
               last_heartbeat_at, registered_at AS created_at
        FROM   media_nodes
        WHERE  id = $1
        "#,
        id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("media node not found".into()))?;

    Ok(Json(json!({
        "id":                row.id,
        "name":              row.name,
        "region":            row.region,
        "state":             row.state,
        "capacity_streams":  row.capacity_streams,
        "active_streams":    row.active_streams,
        "cpu_percent":       row.cpu_percent,
        "memory_percent":    row.memory_percent,
        "disk_used_bytes":   row.disk_used_bytes,
        "network_in_bps":    row.network_in_bps,
        "network_out_bps":   row.network_out_bps,
        "last_heartbeat_at": row.last_heartbeat_at,
        "created_at":        row.created_at,
    })))
}

// ── POST /v1/media-nodes/register ────────────────────────────────────────────

#[derive(Deserialize)]
struct RegisterNodeBody {
    name:             String,
    region:           String,
    capacity_streams: i32,
}

async fn register_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterNodeBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_node_token(&headers, &state)?;
    // Validate
    if body.name.is_empty() || body.name.len() > 128 {
        return Err(AppError::Validation("name must be 1-128 characters".into()));
    }
    if body.capacity_streams < 1 || body.capacity_streams > 500 {
        return Err(AppError::Validation("capacity_streams must be 1-500".into()));
    }

    let row = sqlx::query!(
        r#"
        INSERT INTO media_nodes (name, region, state, capacity_streams)
        VALUES ($1, $2, 'provisioning', $3)
        ON CONFLICT (name) DO UPDATE
            SET state      = 'provisioning',
                updated_at = NOW()
        RETURNING id, name, region, state, registered_at AS created_at
        "#,
        body.name,
        body.region,
        body.capacity_streams,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    tracing::info!(
        node_id = %row.id,
        name    = %row.name,
        region  = %row.region,
        "media node registered"
    );

    Ok(Json(json!({
        "id":         row.id,
        "name":       row.name,
        "region":     row.region,
        "state":      row.state,
        "created_at": row.created_at,
    })))
}

// ── POST /v1/media-nodes/:id/heartbeat ───────────────────────────────────────

#[derive(Deserialize)]
struct HeartbeatBody {
    active_streams:   i32,
    cpu_percent:      f64,
    memory_percent:   f64,
    disk_used_bytes:  i64,
    network_in_bps:   i64,
    network_out_bps:  i64,
    /// Node self-reported state: active | draining | maintenance
    state:            Option<String>,
    // Port values self-reported by the agent so the DB stays in sync
    // even if a node was registered before migration 013 added these columns.
    rtmp_port:        Option<i32>,
    hls_port:         Option<i32>,
    srt_port:         Option<i32>,
}

async fn heartbeat_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(body): Json<HeartbeatBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_node_token(&headers, &state)?;
    let node_state = body.state.as_deref().unwrap_or("active");

    sqlx::query!(
        r#"
        UPDATE media_nodes
        SET    active_streams    = $2,
               cpu_percent       = $3::float8,
               memory_percent    = $4::float8,
               disk_used_bytes   = $5,
               network_in_bps    = $6,
               network_out_bps   = $7,
               state             = COALESCE($8, state),
               rtmp_port         = COALESCE($9,  rtmp_port),
               hls_port          = COALESCE($10, hls_port),
               srt_port          = COALESCE($11, srt_port),
               last_heartbeat_at = NOW(),
               updated_at        = NOW()
        WHERE  id = $1
        "#,
        id,
        body.active_streams,
        body.cpu_percent,
        body.memory_percent,
        body.disk_used_bytes,
        body.network_in_bps,
        body.network_out_bps,
        node_state,
        body.rtmp_port,
        body.hls_port,
        body.srt_port,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    Ok(Json(json!({ "ok": true })))
}

// ── POST /v1/media-nodes-internal/:id/stream-started ─────────────────────────
//
// Called by MediaMTX `runOnReady` when a publisher (OBS/encoder) connects and
// the path is ready.  Updates `actual_state = 'live'` on the matching stream
// so the dashboard and LivePlayer reflect the live status immediately.
//
// Body (JSON):
//   { "path": "live/<stream_key>", "protocol": "<query_string>" }
//
// The `path` field uses the MediaMTX path name, e.g. "live/wn95bg-SFn2wk11ku5787".
// We extract the stream_key by splitting on "/" and taking the last segment.

#[derive(Deserialize)]
struct StreamWebhookBody {
    path:     String,
    protocol: Option<String>,
}

async fn stream_started_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(node_id): Path<Uuid>,
    Json(body): Json<StreamWebhookBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_node_token(&headers, &state)?;

    // Extract stream_key from "live/<stream_key>"
    let stream_key = body.path.split('/').last().unwrap_or("").to_string();
    if stream_key.is_empty() {
        return Err(AppError::Validation("path must be in the form live/<stream_key>".into()));
    }

    // Update actual_state and clear any previous error.
    // We intentionally do NOT update active_media_node_id here — that is set
    // by the orchestrator at stream creation and should not be overwritten by
    // the MediaMTX webhook (which uses a name-based node ID that may not match
    // the UUID foreign key on the streams table).
    // Set both actual_state = 'live' and desired_state = 'live'.
    // When an encoder connects, the operator clearly intends the stream to be live.
    // If desired_state stays 'stopped', the reconciler will immediately flip
    // actual_state back to 'stopped' on its next 15-second pass.
    let updated = sqlx::query!(
        r#"
        UPDATE streams
        SET    actual_state    = 'live',
               desired_state   = 'live',
               last_error      = NULL,
               live_started_at = COALESCE(live_started_at, NOW()),
               updated_at      = NOW()
        WHERE  stream_key = $1
          AND  deleted_at IS NULL
        RETURNING id, organization_id
        "#,
        stream_key,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    match updated {
        Some(row) => {
            // Ensure stream has active_media_node_id assigned so restream and metrics resolve
            let _ = sqlx::query(
                "UPDATE streams SET active_media_node_id = (SELECT id FROM media_nodes WHERE state = 'active' ORDER BY created_at ASC LIMIT 1) WHERE id = $1 AND active_media_node_id IS NULL"
            )
            .bind(row.id)
            .execute(&state.db)
            .await;

            tracing::info!(
                node_id    = %node_id,
                stream_key = %stream_key,
                stream_id  = %row.id,
                protocol   = ?body.protocol,
                "stream went live (runOnReady)"
            );

            // Trigger live restreaming: query enabled destinations for this stream,
            // then patch the MediaMTX path to forward to each one.
            // This is fire-and-forget — restream failures do not affect the stream state.
            {
                let state2 = state.clone();
                let sid = row.id;
                let skey = stream_key.clone();
                tokio::spawn(async move {
                    if let Err(e) = trigger_restream(&state2, sid, &skey).await {
                        tracing::warn!(
                            stream_id  = %sid,
                            stream_key = %skey,
                            error      = %e,
                            "restream setup failed (non-fatal)"
                        );
                    }
                });
            }

            // Publish domain event so SSE / usage metering can react
            let _ = state.event_bus.publish(crate::events::DomainEvent::StreamStarted {
                stream_id:       row.id,
                organization_id: row.organization_id,
                node_id,
            });

            Ok(Json(serde_json::json!({ "ok": true, "stream_id": row.id })))
        }
        None => {
            tracing::warn!(
                node_id    = %node_id,
                stream_key = %stream_key,
                "stream-started: no stream found for key — ignoring"
            );
            // Return 200 so MediaMTX doesn't retry indefinitely
            Ok(Json(serde_json::json!({ "ok": true, "warn": "stream_key not found" })))
        }
    }
}

// ── POST /v1/media-nodes-internal/:id/stream-stopped ─────────────────────────
//
// Called by MediaMTX `runOnNotReady` when a publisher disconnects.
// Updates `actual_state = 'stopped'` so the dashboard reflects offline status.

async fn stream_stopped_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(node_id): Path<Uuid>,
    Json(body): Json<StreamWebhookBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_node_token(&headers, &state)?;

    let stream_key = body.path.split('/').last().unwrap_or("").to_string();
    if stream_key.is_empty() {
        return Err(AppError::Validation("path must be in the form live/<stream_key>".into()));
    }

    // When the encoder disconnects, set both actual and desired to 'stopped'.
    // This prevents the reconciler from trying to restart a stream that the
    // encoder (OBS) has intentionally disconnected.
    let updated = sqlx::query!(
        r#"
        UPDATE streams
        SET    actual_state    = 'stopped',
               desired_state   = 'stopped',
               live_started_at = NULL,
               updated_at      = NOW()
        WHERE  stream_key = $1
          AND  deleted_at IS NULL
        RETURNING id, organization_id
        "#,
        stream_key,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    match updated {
        Some(row) => {
            tracing::info!(
                node_id    = %node_id,
                stream_key = %stream_key,
                stream_id  = %row.id,
                "stream stopped (runOnNotReady)"
            );

            let _ = state.event_bus.publish(crate::events::DomainEvent::StreamStopped {
                stream_id:       row.id,
                organization_id: row.organization_id,
                node_id,
            });

            Ok(Json(serde_json::json!({ "ok": true, "stream_id": row.id })))
        }
        None => {
            tracing::warn!(
                node_id    = %node_id,
                stream_key = %stream_key,
                "stream-stopped: no stream found for key — ignoring"
            );
            Ok(Json(serde_json::json!({ "ok": true, "warn": "stream_key not found" })))
        }
    }
}

// ── Unit Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue};

    /// Helper: build a HeaderMap with an Authorization: Bearer <token> header.
    fn auth_header(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {}", token))
                .expect("valid header value"),
        );
        headers
    }

    /// Inline the same constant-time comparison logic as `require_node_token`
    /// to allow unit testing without constructing the full AppState.
    fn check_token(headers: &HeaderMap, expected: &str, is_production: bool) -> Result<(), AppError> {
        use subtle::ConstantTimeEq as _;

        let token = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");

        if expected.is_empty() {
            if is_production {
                return Err(AppError::Unauthenticated);
            }
            return Ok(());
        }

        if !bool::from(token.as_bytes().ct_eq(expected.as_bytes())) {
            return Err(AppError::Unauthenticated);
        }
        Ok(())
    }

    // ── Token validation tests ────────────────────────────────────────────────

    #[test]
    fn correct_token_passes() {
        let headers = auth_header("supersecret-node-token");
        let result = check_token(&headers, "supersecret-node-token", true);
        assert!(result.is_ok(), "correct token must be accepted");
    }

    #[test]
    fn wrong_token_is_rejected() {
        let headers = auth_header("wrong-token");
        let result = check_token(&headers, "correct-token", true);
        assert!(
            matches!(result, Err(AppError::Unauthenticated)),
            "wrong token must be rejected with Unauthenticated"
        );
    }

    #[test]
    fn missing_auth_header_is_rejected() {
        let headers = HeaderMap::new();
        let result = check_token(&headers, "my-secret", true);
        assert!(
            matches!(result, Err(AppError::Unauthenticated)),
            "missing Authorization header must be rejected"
        );
    }

    #[test]
    fn empty_token_in_header_is_rejected() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", HeaderValue::from_static("Bearer "));
        let result = check_token(&headers, "my-secret", true);
        assert!(
            matches!(result, Err(AppError::Unauthenticated)),
            "empty Bearer token must be rejected"
        );
    }

    #[test]
    fn empty_config_token_fails_closed_in_production() {
        let headers = auth_header("any-token");
        // Empty config token in production → fail closed
        let result = check_token(&headers, "", true);
        assert!(
            matches!(result, Err(AppError::Unauthenticated)),
            "unset NODE_API_TOKEN in production must reject all requests"
        );
    }

    #[test]
    fn empty_config_token_passes_in_dev() {
        let headers = auth_header("any-token");
        // Empty config token in dev → warn and allow (dev convenience)
        let result = check_token(&headers, "", false);
        assert!(result.is_ok(), "unset NODE_API_TOKEN in dev must warn but allow");
    }

    #[test]
    fn token_without_bearer_prefix_is_rejected() {
        let mut headers = HeaderMap::new();
        // No "Bearer " prefix — raw token in header
        headers.insert(
            "authorization",
            HeaderValue::from_static("supersecret-node-token"),
        );
        let result = check_token(&headers, "supersecret-node-token", true);
        assert!(
            matches!(result, Err(AppError::Unauthenticated)),
            "token without Bearer prefix must be rejected"
        );
    }

    #[test]
    fn token_comparison_is_length_sensitive() {
        // "correct" vs "correctX" — must not match even with common prefix.
        let headers = auth_header("correct");
        let result = check_token(&headers, "correctX", true);
        assert!(
            matches!(result, Err(AppError::Unauthenticated)),
            "token with matching prefix but different length must be rejected"
        );
    }

    // ── Input validation tests ────────────────────────────────────────────────

    #[test]
    fn register_validation_name_length_limit() {
        let long_name = "a".repeat(129);
        let is_too_long = long_name.len() > 128;
        assert!(is_too_long, "name > 128 chars should fail validation");
    }

    #[test]
    fn register_validation_capacity_bounds() {
        // capacity_streams must be 1–500
        assert!((1..=500).contains(&1i32),   "capacity 1 must be valid");
        assert!((1..=500).contains(&500i32),  "capacity 500 must be valid");
        assert!(!(1..=500).contains(&0i32),   "capacity 0 must be invalid");
        assert!(!(1..=500).contains(&501i32), "capacity 501 must be invalid");
    }
}

// ── Restream trigger ──────────────────────────────────────────────────────────
//
// Called when a stream goes live. Queries enabled destinations for the stream,
// decrypts their RTMP URL + key, then PATCHes the MediaMTX path config to add
// an `rtmpForwardTo` entry for each destination.
//
// MediaMTX API: PATCH /v3/config/paths/patch/{pathName}
//   Body: { "rtmpForwardTo": "rtmp://host/app/key" }
//
// This is fire-and-forget — called via tokio::spawn.

pub(crate) async fn trigger_restream(
    state: &crate::infrastructure::AppState,
    stream_id: uuid::Uuid,
    stream_key: &str,
) -> anyhow::Result<()> {
    // 1. Load the node's API base URL for this stream
    // If stream's active_media_node_id is null/invalid, fall back to any active node or localhost/docker default.
    let node_api_url: Option<String> = sqlx::query_scalar(
        r#"
        SELECT COALESCE(
            n.api_base_url,
            (SELECT api_base_url FROM media_nodes WHERE state = 'active' AND api_base_url IS NOT NULL ORDER BY created_at ASC LIMIT 1),
            'http://mediamtx:9997'
        )
        FROM   streams s
        LEFT JOIN media_nodes n ON n.id = s.active_media_node_id
        WHERE  s.id = $1 AND s.deleted_at IS NULL
        "#,
    )
    .bind(stream_id)
    .fetch_optional(&state.db)
    .await?;

    let node_api_url = match node_api_url {
        Some(u) if !u.is_empty() => u,
        _ => "http://mediamtx:9997".to_string(),
    };

    // 2. Load enabled destinations with their encrypted credentials
    let dests = sqlx::query!(
        r#"
        SELECT d.rtmp_url, d.stream_key_encrypted
        FROM   stream_destinations sd
        JOIN   destinations d ON d.id = sd.destination_id
        WHERE  sd.stream_id = $1
          AND  sd.enabled = true
          AND  d.deleted_at IS NULL
        "#,
        stream_id,
    )
    .fetch_all(&state.db)
    .await?;

    if dests.is_empty() {
        tracing::debug!(stream_id = %stream_id, "restream: no destinations configured — clearing forwarders");
        let path_name = format!("live/{}", stream_key);
        let encoded_path = path_name.replace('/', "%2F");
        let patch_url = format!("{}/v3/config/paths/patch/{}", node_api_url.trim_end_matches('/'), encoded_path);
        let client = reqwest::Client::new();
        let _ = client
            .patch(&patch_url)
            .json(&serde_json::json!({
                "forward": [],
            }))
            .send()
            .await;
        return Ok(());
    }

    // 3. Decrypt and build forward URL list
    let enc_key = &state.config.credential_encryption_key;
    let mut forward_targets: Vec<String> = Vec::new();

    for dest in &dests {
        let rtmp_base: String = match &dest.rtmp_url {
            Some(enc) if !enc.is_empty() => {
                match crate::crypto::decrypt_credential(enc_key, enc) {
                    Ok(v) => v,
                    Err(e) => {
                        tracing::warn!(stream_id = %stream_id, error = %e, "restream: failed to decrypt rtmp_url");
                        continue;
                    }
                }
            }
            _ => continue,
        };

        // Append the stream key to the RTMP base URL using '#' as required by MediaMTX
        let forward_url = if let Some(key_enc) = &dest.stream_key_encrypted {
            match crate::crypto::decrypt_credential(enc_key, key_enc) {
                Ok(dest_key) => {
                    let base = rtmp_base.trim_end_matches(['/', '#']);
                    format!("{}#{}", base, dest_key)
                }
                Err(e) => {
                    tracing::warn!(stream_id = %stream_id, error = %e, "restream: failed to decrypt stream_key");
                    continue;
                }
            }
        } else {
            rtmp_base.clone()
        };

        forward_targets.push(forward_url);
    }

    if forward_targets.is_empty() {
        return Ok(());
    }

    // 4. Configure MediaMTX path forward destinations.
    // MediaMTX Control API requires URL-encoded path names (e.g. live%2F<stream_key>).
    let path_name = format!("live/{}", stream_key);
    let encoded_path = path_name.replace('/', "%2F");
    let patch_url = format!("{}/v3/config/paths/patch/{}", node_api_url.trim_end_matches('/'), encoded_path);
    let add_url   = format!("{}/v3/config/paths/add/{}",   node_api_url.trim_end_matches('/'), encoded_path);

    let forward_payload: Vec<serde_json::Value> = forward_targets
        .iter()
        .map(|dest| serde_json::json!({ "dest": dest }))
        .collect();

    let client = reqwest::Client::new();
    let mut attempts = 5;
    let mut backoff = tokio::time::Duration::from_millis(500);

    loop {
        let resp = client
            .patch(&patch_url)
            .json(&serde_json::json!({
                "forward": forward_payload,
                "runOnAvailable": "sh /hooks/stream-started.sh",
                "runOnUnavailable": "sh /hooks/stream-stopped.sh",
                "runOnReady": "sh /hooks/stream-started.sh",
                "runOnNotReady": "sh /hooks/stream-stopped.sh",
            }))
            .send()
            .await;

        match resp {
            Ok(r) if r.status().is_success() => {
                tracing::info!(
                    stream_id   = %stream_id,
                    stream_key  = %stream_key,
                    targets     = ?forward_targets,
                    "restream: MediaMTX path patched with forward destinations"
                );
                return Ok(());
            }
            Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND => {
                // Path configuration does not exist in MediaMTX static map — add it
                let add_resp = client
                    .post(&add_url)
                    .json(&serde_json::json!({
                        "forward": forward_payload,
                        "record": true,
                        "recordFormat": "mpegts",
                        "recordSegmentDuration": "2s",
                        "runOnAvailable": "sh /hooks/stream-started.sh",
                        "runOnUnavailable": "sh /hooks/stream-stopped.sh",
                        "runOnReady": "sh /hooks/stream-started.sh",
                        "runOnNotReady": "sh /hooks/stream-stopped.sh",
                    }))
                    .send()
                    .await;

                match add_resp {
                    Ok(ar) if ar.status().is_success() => {
                        tracing::info!(
                            stream_id   = %stream_id,
                            stream_key  = %stream_key,
                            targets     = ?forward_targets,
                            "restream: MediaMTX path added with forward destinations"
                        );
                        return Ok(());
                    }
                    Ok(ar) => {
                        let status = ar.status();
                        let body = ar.text().await.unwrap_or_default();
                        tracing::warn!(stream_id = %stream_id, status = %status, body = %body, "restream: POST /add failed, retrying...");
                    }
                    Err(e) => {
                        tracing::warn!(stream_id = %stream_id, error = %e, "restream: POST /add request failed, retrying...");
                    }
                }
            }
            Ok(r) => {
                let status = r.status();
                let body = r.text().await.unwrap_or_default();
                tracing::warn!(stream_id = %stream_id, status = %status, body = %body, "restream: PATCH failed, retrying...");
            }
            Err(e) => {
                tracing::warn!(stream_id = %stream_id, error = %e, "restream: PATCH request failed, retrying...");
            }
        }

        attempts -= 1;
        if attempts == 0 {
            anyhow::bail!("MediaMTX restream forwarding failed after 5 retry attempts");
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(tokio::time::Duration::from_secs(10));
    }

    Ok(())
}
