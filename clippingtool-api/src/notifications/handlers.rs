//! HTTP handlers for the notifications domain.
//!
//! Routes:
//!   GET /v1/notifications?organization_id=… — list recent notifications
//!   GET /v1/notifications/stream             — SSE live notification stream
//!   POST /v1/notifications/:id/read          — mark notification as read

use axum::{
    extract::{Path, Query, State},
    response::{sse::{Event, KeepAlive, Sse}, IntoResponse},
    routing::{get, post},
    Json, Router,
};
use futures::stream::{self, Stream, StreamExt as _};
use serde::Deserialize;
use serde_json::json;
use std::{convert::Infallible, pin::Pin, time::Duration};
use uuid::Uuid;

use crate::{
    auth::middleware::AuthUser,
    errors::AppError,
    events::DomainEvent,
    infrastructure::AppState,
};

/// Mount notifications routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/",          get(list_handler))
        .route("/stream",    get(sse_handler))
        .route("/:id/read",  post(mark_read_handler))
}

#[derive(Deserialize)]
struct ListQuery {
    organization_id: Uuid,
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
    /// Filter: unread | all
    #[serde(default = "default_filter")]
    filter: String,
}

fn default_limit() -> i64 { 50 }
fn default_filter() -> String { "all".to_string() }

// ── GET /v1/notifications ─────────────────────────────────────────────────────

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

    let unread_only = q.filter == "unread";

    #[derive(sqlx::FromRow)]
    struct NotificationRow {
        id: uuid::Uuid,
        user_id: uuid::Uuid,
        title: String,
        body: String,
        notification_type: String,
        read_at: Option<chrono::DateTime<chrono::Utc>>,
        created_at: chrono::DateTime<chrono::Utc>,
    }

    let rows: Vec<NotificationRow> = sqlx::query_as(
        r#"
        SELECT id, user_id, title, body, notification_type,
               read_at, created_at
        FROM   notifications
        WHERE  organization_id = $1
          AND  user_id         = $2
          AND  ($4 = false OR read_at IS NULL)
        ORDER  BY created_at DESC
        LIMIT  $3
        "#,
    )
    .bind(q.organization_id)
    .bind(user.id)
    .bind(q.limit)
    .bind(unread_only)
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":                r.id,
        "title":             r.title,
        "body":              r.body,
        "notification_type": r.notification_type,
        "read":              r.read_at.is_some(),
        "read_at":           r.read_at,
        "created_at":        r.created_at,
    })).collect();

    Ok(Json(json!({ "data": data })))
}

// ── GET /v1/notifications/stream  (SSE) ───────────────────────────────────────
//
// Streams real-time domain events to the authenticated client.
// The JWT is validated ONCE by the auth middleware before this handler runs.
//
// Events emitted (matching SseEventType in the frontend sse.ts):
//   stream.live    — { stream_id, organization_id } when a stream goes live
//   stream.offline — { stream_id, organization_id } when a stream stops
//   job.complete   — { clip_id, organization_id }   when a clip finishes
//   job.failed     — { clip_id, organization_id }   when a clip fails
//
// The frontend listens with:
//   sse.on('stream.live', handler)
//   sse.on('stream.offline', handler)
//
// Implementation: subscribes to the in-process EventBus broadcast channel.
// When the API runs as multiple instances this must be replaced with Redis
// Pub/Sub — see events.rs for the scale-out path.

async fn sse_handler(
    State(state): State<AppState>,
    user: AuthUser,
) -> impl IntoResponse {
    let user_id = user.id.to_string();

    // Subscribe to the in-process event bus BEFORE sending the connected event
    // so we never miss an event that fires between connection and subscription.
    let rx = state.event_bus.subscribe();

    // Build a stream of SSE events.
    // 1. An initial "connected" event so the client knows the connection is up.
    // 2. Followed by a long-lived stream that converts DomainEvents → SSE events.
    //
    // We filter to events that match the authenticated user's organization
    // memberships.  For the MVP we forward all events the user could see —
    // a production deployment would add per-org membership checks here.
    let connected_event = Ok::<Event, Infallible>(
        Event::default()
            .event("connected")
            .data(json!({ "user_id": user_id, "message": "notification stream connected" }).to_string()),
    );

    let event_stream: Pin<Box<dyn Stream<Item = Result<Event, Infallible>> + Send>> =
        Box::pin(stream::unfold(rx, |mut rx| async move {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        if let Some(sse_event) = domain_event_to_sse(&event) {
                            return Some((Ok(sse_event), rx));
                        }
                        // Event type we don't forward — loop and wait for the next one
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        // The broadcast channel is full — we skipped n events.
                        // Log and continue; missing a heartbeat is non-fatal.
                        tracing::warn!(skipped = n, "SSE stream: lagged on event bus — some events dropped");
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        // Channel closed — server shutting down
                        return None;
                    }
                }
            }
        }));

    let combined = stream::once(async move { connected_event }).chain(event_stream);

    Sse::new(combined).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    )
}

/// Convert a DomainEvent into an SSE Event for the frontend.
/// Returns `None` for event types we don't forward over SSE.
fn domain_event_to_sse(event: &DomainEvent) -> Option<Event> {
    match event {
        DomainEvent::StreamStarted { stream_id, organization_id, .. } => {
            Some(
                Event::default()
                    .event("stream.live")
                    .data(json!({
                        "type":            "stream.live",
                        "data": {
                            "stream_id":       stream_id,
                            "organization_id": organization_id,
                        }
                    }).to_string()),
            )
        }
        DomainEvent::StreamStopped { stream_id, organization_id, .. } => {
            Some(
                Event::default()
                    .event("stream.offline")
                    .data(json!({
                        "type":            "stream.offline",
                        "data": {
                            "stream_id":       stream_id,
                            "organization_id": organization_id,
                        }
                    }).to_string()),
            )
        }
        DomainEvent::ClipReady { clip_id, organization_id, .. } => {
            Some(
                Event::default()
                    .event("job.complete")
                    .data(json!({
                        "type": "job.complete",
                        "data": {
                            "clip_id":         clip_id,
                            "organization_id": organization_id,
                        }
                    }).to_string()),
            )
        }
        DomainEvent::ClipFailed { clip_id, organization_id, reason } => {
            Some(
                Event::default()
                    .event("job.failed")
                    .data(json!({
                        "type": "job.failed",
                        "data": {
                            "clip_id":         clip_id,
                            "organization_id": organization_id,
                            "reason":          reason,
                        }
                    }).to_string()),
            )
        }
        // All other events are not forwarded to the frontend SSE stream
        _ => None,
    }
}

// ── POST /v1/notifications/:id/read ──────────────────────────────────────────

async fn mark_read_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let affected = sqlx::query!(
        r#"
        UPDATE notifications
        SET    read_at = NOW()
        WHERE  id      = $1
          AND  user_id = $2
          AND  read_at IS NULL
        "#,
        id,
        user.id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        return Err(AppError::NotFound("notification not found".into()));
    }

    Ok(Json(json!({ "read": true })))
}
