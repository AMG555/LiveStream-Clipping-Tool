//! Metrics handlers.
//!
//! Routes:
//!   GET /v1/metrics/queues   — current queue depths + oldest job age per pool
//!   GET /v1/metrics/nodes    — current media node load summary
//!   GET /v1/metrics/workers  — current worker pool utilization summary
//!
//! These endpoints are consumed by:
//!   - Autoscaler scripts (Hetzner/AWS cloud APIs)
//!   - Grafana dashboards (via Prometheus scrape or direct query)
//!   - Internal admin UI
//!
//! No tenant scoping — these are infrastructure-level metrics.
//! In production, restrict to internal networks or an admin role.

use axum::{
    extract::State,
    routing::get,
    Json, Router,
};
use serde_json::json;

use crate::{
    auth::middleware::AuthUser,
    errors::AppError,
    infrastructure::AppState,
};

/// Mount metrics routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/queues",  get(queue_metrics_handler))
        .route("/nodes",   get(node_metrics_handler))
        .route("/workers", get(worker_metrics_handler))
}

// ── GET /v1/metrics/queues ────────────────────────────────────────────────────

/// Returns latest queue depth snapshot per pool.
///
/// Autoscalers poll this to decide when to spin up/down FFmpeg workers.
///
/// Response example:
/// ```json
/// {
///   "queues": [
///     { "pool": "copy", "depth": 12, "oldest_job_age_secs": 45, "active_workers": 2 },
///     { "pool": "cpu",  "depth": 3,  "oldest_job_age_secs": 22, "active_workers": 1 },
///     { "pool": "thumbnail", "depth": 0, "oldest_job_age_secs": null, "active_workers": 1 }
///   ],
///   "recorded_at": "2025-01-15T11:23:00Z"
/// }
/// ```
async fn queue_metrics_handler(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<serde_json::Value>, AppError> {
    // Latest snapshot per pool (most recent recorded_at per worker_pool)
    let rows = sqlx::query!(
        r#"
        SELECT DISTINCT ON (worker_pool)
               worker_pool, queue_name, depth,
               oldest_job_age_secs, active_workers, recorded_at
        FROM   queue_depth_snapshots
        ORDER  BY worker_pool, recorded_at DESC
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let recorded_at = rows.first().map(|r| r.recorded_at);

    let queues: Vec<_> = rows.iter().map(|r| json!({
        "pool":                 r.worker_pool,
        "queue_name":           r.queue_name,
        "depth":                r.depth,
        "oldest_job_age_secs":  r.oldest_job_age_secs,
        "active_workers":       r.active_workers,
        "recorded_at":          r.recorded_at,
    })).collect();

    Ok(Json(json!({
        "queues":      queues,
        "recorded_at": recorded_at,
    })))
}

// ── GET /v1/metrics/nodes ─────────────────────────────────────────────────────

async fn node_metrics_handler(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<serde_json::Value>, AppError> {
    #[derive(sqlx::FromRow)]
    struct NodeRow {
        id: uuid::Uuid,
        name: String,
        region: String,
        state: String,
        capacity_streams: i32,
        active_streams: i32,
        cpu_percent: Option<f64>,
        memory_percent: Option<f64>,
        disk_used_bytes: Option<i64>,
        network_in_bps: Option<i64>,
        network_out_bps: Option<i64>,
        last_heartbeat_at: Option<chrono::DateTime<chrono::Utc>>,
        heartbeat_age_secs: Option<i32>,
    }

    let rows: Vec<NodeRow> = sqlx::query_as(
        r#"
        SELECT id, name, region, state,
               capacity_streams, active_streams,
               cpu_percent::float8, memory_percent::float8,
               disk_used_bytes, network_in_bps, network_out_bps,
               last_heartbeat_at,
               EXTRACT(EPOCH FROM (NOW() - last_heartbeat_at))::INTEGER AS heartbeat_age_secs
        FROM   media_nodes
        ORDER  BY region, name
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let total_capacity: i32  = rows.iter().map(|r| r.capacity_streams).sum();
    let total_active:   i32  = rows.iter().map(|r| r.active_streams).sum();
    let healthy_nodes         = rows.iter().filter(|r| r.state == "active").count();

    let nodes: Vec<_> = rows.iter().map(|r| json!({
        "id":                r.id,
        "name":              r.name,
        "region":            r.region,
        "state":             r.state,
        "capacity_streams":  r.capacity_streams,
        "active_streams":    r.active_streams,
        "utilization_pct":   if r.capacity_streams > 0 {
            (r.active_streams as f64 / r.capacity_streams as f64 * 100.0).round() as i64
        } else { 0 },
        "cpu_percent":       r.cpu_percent,
        "memory_percent":    r.memory_percent,
        "disk_used_bytes":   r.disk_used_bytes,
        "network_in_bps":    r.network_in_bps,
        "network_out_bps":   r.network_out_bps,
        "last_heartbeat_at": r.last_heartbeat_at,
        "heartbeat_age_secs": r.heartbeat_age_secs,
    })).collect();

    Ok(Json(json!({
        "total_capacity":  total_capacity,
        "total_active":    total_active,
        "healthy_nodes":   healthy_nodes,
        "total_nodes":     rows.len(),
        "nodes":           nodes,
    })))
}

// ── GET /v1/metrics/workers ───────────────────────────────────────────────────

async fn worker_metrics_handler(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<serde_json::Value>, AppError> {
    let rows = sqlx::query!(
        r#"
        SELECT worker_pool,
               COUNT(*)                                  AS total_workers,
               COUNT(*) FILTER (WHERE state = 'ready')   AS ready_workers,
               COUNT(*) FILTER (WHERE state = 'busy')    AS busy_workers,
               COUNT(*) FILTER (WHERE state = 'draining') AS draining_workers,
               SUM(max_concurrency)                      AS total_capacity,
               SUM(active_jobs)                          AS total_active_jobs,
               MAX(last_heartbeat_at)                    AS latest_heartbeat_at
        FROM   worker_pool_members
        WHERE  state != 'offline'
        GROUP  BY worker_pool
        ORDER  BY worker_pool
        "#,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let pools: Vec<_> = rows.iter().map(|r| {
        let capacity    = r.total_capacity.unwrap_or(0);
        let active_jobs = r.total_active_jobs.unwrap_or(0);
        json!({
            "pool":              r.worker_pool,
            "total_workers":     r.total_workers.unwrap_or(0),
            "ready_workers":     r.ready_workers.unwrap_or(0),
            "busy_workers":      r.busy_workers.unwrap_or(0),
            "draining_workers":  r.draining_workers.unwrap_or(0),
            "total_capacity":    capacity,
            "active_jobs":       active_jobs,
            "utilization_pct":   if capacity > 0 {
                (active_jobs as f64 / capacity as f64 * 100.0).round() as i64
            } else { 0 },
            "latest_heartbeat_at": r.latest_heartbeat_at,
        })
    }).collect();

    Ok(Json(json!({
        "pools": pools,
        "pool_count": pools.len(),
    })))
}
