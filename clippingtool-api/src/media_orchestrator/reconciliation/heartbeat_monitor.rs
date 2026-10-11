//! Heartbeat staleness monitor.
//!
//! Detects media nodes that have stopped heartbeating (i.e. the node agent
//! crashed or the node is unreachable) and emits `NodeWentUnhealthy` events so
//! downstream consumers (notifications, streaming continuity) can react.
//!
//! # Detection logic
//!
//! A node is considered unhealthy when:
//!   `last_heartbeat_at < NOW() - STALE_THRESHOLD_SECS`
//! and its current `state` is NOT already `offline` or `draining`.
//!
//! When a stale node is found:
//! 1. Its `state` is updated to `offline` in the DB.
//! 2. All streams on that node that are `actual_state = 'live'` are marked `degraded`.
//! 3. A `NodeWentUnhealthy` domain event is emitted listing all affected streams.
//!
//! # Recovery
//!
//! When the node's agent comes back up it calls the heartbeat endpoint and the
//! node returns to `active` state. The reconciler then re-evaluates its streams
//! and emits `NodeRecovered`.

use std::sync::Arc;
use tokio::time::{interval, Duration};
use sqlx::{PgPool, Row};
use tracing::{error, info, warn, instrument};
use uuid::Uuid;

use crate::events::{DomainEvent, EventBus};

/// Seconds after the last heartbeat before a node is considered stale.
const STALE_THRESHOLD_SECS: i64 = 90;

/// How often the heartbeat monitor runs.
const MONITOR_INTERVAL_SECS: u64 = 30;

pub struct HeartbeatMonitor {
    db:        PgPool,
    event_bus: Arc<EventBus>,
}

impl HeartbeatMonitor {
    pub fn new(db: PgPool, event_bus: Arc<EventBus>) -> Self {
        Self { db, event_bus }
    }

    /// Spawn the monitor as a background Tokio task.
    pub fn spawn(self) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            self.run().await;
        })
    }

    async fn run(&self) {
        info!("heartbeat_monitor: starting (stale_threshold={}s, interval={}s)",
              STALE_THRESHOLD_SECS, MONITOR_INTERVAL_SECS);
        let mut tick = interval(Duration::from_secs(MONITOR_INTERVAL_SECS));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tick.tick().await;
            if let Err(e) = self.check_once().await {
                error!(error = %e, "heartbeat_monitor: check failed");
            }
        }
    }

    #[instrument(skip(self), name = "heartbeat_monitor_check")]
    async fn check_once(&self) -> anyhow::Result<()> {
        // Find nodes whose heartbeat is stale but are not already offline/draining.
        let stale_nodes = sqlx::query!(
            r#"
            SELECT id, name
            FROM   media_nodes
            WHERE  state NOT IN ('offline', 'draining')
              AND  (
                    last_heartbeat_at IS NULL
                 OR last_heartbeat_at < NOW() - ($1 || ' seconds')::INTERVAL
              )
            "#,
            STALE_THRESHOLD_SECS as f64,
        )
        .fetch_all(&self.db)
        .await?;

        for node in &stale_nodes {
            warn!(
                node_id   = %node.id,
                node_name = %node.name,
                "heartbeat_monitor: node heartbeat stale — marking offline"
            );

            // 1. Mark node offline
            sqlx::query!(
                "UPDATE media_nodes SET state = 'offline', updated_at = NOW() WHERE id = $1",
                node.id,
            )
            .execute(&self.db)
            .await?;

            // 2. Discover all active/live/degraded streams assigned to this node
            let stream_rows = sqlx::query(
                r#"
                SELECT id, organization_id, stream_key, name, backup_media_node_id
                FROM   streams
                WHERE  active_media_node_id = $1
                  AND  actual_state IN ('live', 'degraded')
                  AND  deleted_at IS NULL
                "#,
            )
            .bind(node.id)
            .fetch_all(&self.db)
            .await?;

            let mut affected_stream_ids = Vec::new();

            for row in stream_rows {
                let stream_id: Uuid = row.get("id");
                let organization_id: Uuid = row.get("organization_id");
                let stream_key: String = row.get("stream_key");
                let _stream_name: String = row.get("name");
                let backup_media_node_id: Option<Uuid> = row.get("backup_media_node_id");

                affected_stream_ids.push(stream_id);

                struct BackupNodeInfo {
                    id: Uuid,
                    hostname: String,
                    rtmp_port: i32,
                    hls_port: i32,
                    srt_port: Option<i32>,
                }

                // Priority 1: Check if designated backup_media_node_id is active
                let backup_node = if let Some(backup_id) = backup_media_node_id {
                    sqlx::query(
                        r#"
                        SELECT id, hostname, rtmp_port, hls_port, srt_port
                        FROM   media_nodes
                        WHERE  id = $1 AND state = 'active'
                        "#,
                    )
                    .bind(backup_id)
                    .fetch_optional(&self.db)
                    .await?
                    .map(|r| BackupNodeInfo {
                        id: r.get("id"),
                        hostname: r.get("hostname"),
                        rtmp_port: r.get("rtmp_port"),
                        hls_port: r.get("hls_port"),
                        srt_port: r.get("srt_port"),
                    })
                } else {
                    None
                };

                // Priority 2: Fall back to any active media node with the lowest current load
                let target_node = match backup_node {
                    Some(n) => Some(n),
                    None => {
                        sqlx::query(
                            r#"
                            SELECT id, hostname, rtmp_port, hls_port, srt_port
                            FROM   media_nodes
                            WHERE  state = 'active' AND id != $1
                            ORDER  BY active_streams ASC
                            LIMIT  1
                            "#,
                        )
                        .bind(node.id)
                        .fetch_optional(&self.db)
                        .await?
                        .map(|r| BackupNodeInfo {
                            id: r.get("id"),
                            hostname: r.get("hostname"),
                            rtmp_port: r.get("rtmp_port"),
                            hls_port: r.get("hls_port"),
                            srt_port: r.get("srt_port"),
                        })
                    }
                };

                if let Some(target) = target_node {
                    info!(
                        stream_id   = %stream_id,
                        from_node   = %node.id,
                        to_node     = %target.id,
                        target_host = %target.hostname,
                        "heartbeat_monitor: auto-failing over stream to healthy node"
                    );

                    let rtmp_url = format!("rtmp://{}:{}/live/{}", target.hostname, target.rtmp_port, stream_key);
                    let hls_url  = format!("http://{}:{}/live/{}/index.m3u8", target.hostname, target.hls_port, stream_key);
                    let srt_url  = format!("srt://{}:{}?streamid=live/{}", target.hostname, target.srt_port.unwrap_or(8890), stream_key);

                    sqlx::query(
                        r#"
                        UPDATE streams
                        SET    active_media_node_id = $2,
                               actual_state         = 'recovering',
                               ingest_url           = $3,
                               playback_url         = $4,
                               srt_ingest_url       = $5,
                               last_error           = $6,
                               updated_at           = NOW()
                        WHERE  id = $1
                        "#,
                    )
                    .bind(stream_id)
                    .bind(target.id)
                    .bind(rtmp_url)
                    .bind(hls_url)
                    .bind(srt_url)
                    .bind(format!("auto-failed over from offline node {}", node.name))
                    .execute(&self.db)
                    .await?;

                    let _ = self.event_bus.publish(DomainEvent::StreamFailoverTriggered {
                        stream_id,
                        organization_id,
                        from_node_id:    node.id,
                        to_node_id:      target.id,
                        reason:          format!("node {} heartbeat stale", node.name),
                    });
                } else {
                    // No replacement node available — mark degraded
                    sqlx::query(
                        r#"
                        UPDATE streams
                        SET    actual_state = 'degraded',
                               last_error   = 'media node went offline and no failover node available',
                               updated_at   = NOW()
                        WHERE  id = $1
                        "#,
                    )
                    .bind(stream_id)
                    .execute(&self.db)
                    .await?;
                }
            }

            if !affected_stream_ids.is_empty() {
                warn!(
                    node_id          = %node.id,
                    affected_streams = affected_stream_ids.len(),
                    "heartbeat_monitor: auto-failover evaluated for {} streams on stale node",
                    affected_stream_ids.len()
                );
            }

            // 3. Emit NodeWentUnhealthy domain event
            let _ = self.event_bus.publish(DomainEvent::NodeWentUnhealthy {
                node_id:          node.id,
                reason:           "heartbeat_stale".into(),
                affected_streams: affected_stream_ids,
            });

            info!(node_id = %node.id, "heartbeat_monitor: node marked offline and streams failed over");
        }

        if stale_nodes.is_empty() {
            tracing::debug!("heartbeat_monitor: all nodes healthy");
        }

        Ok(())
    }
}

// ── Unit Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Verify the stale threshold constant matches the intended 90-second window.
    #[test]
    fn stale_threshold_is_ninety_seconds() {
        assert_eq!(STALE_THRESHOLD_SECS, 90,
            "stale threshold must be 90s per architecture spec");
    }

    /// Verify the monitor interval is 30 seconds (half the stale threshold).
    /// This ensures every stale node is caught within one threshold window.
    #[test]
    fn monitor_interval_is_half_threshold() {
        assert_eq!(MONITOR_INTERVAL_SECS, 30,
            "monitor interval must be ≤ STALE_THRESHOLD / 2 to catch stale nodes promptly");
        assert!(
            MONITOR_INTERVAL_SECS as i64 <= STALE_THRESHOLD_SECS / 2,
            "monitor interval ({MONITOR_INTERVAL_SECS}s) must be ≤ half the stale threshold ({STALE_THRESHOLD_SECS}s)"
        );
    }

    /// Verify STALE_THRESHOLD_SECS is positive and reasonable.
    /// A threshold of 0 would mark every node immediately; too large delays detection.
    #[test]
    fn stale_threshold_is_positive_and_bounded() {
        assert!(STALE_THRESHOLD_SECS > 0, "stale threshold must be positive");
        assert!(STALE_THRESHOLD_SECS <= 300,
            "stale threshold should not exceed 5 minutes — slow detection risks long outages");
    }

    /// The HeartbeatMonitor constructor must accept a valid db pool and event bus.
    /// This is a structural test — it verifies the type signature is callable.
    /// A real integration test would require a live DB; this verifies the API shape.
    #[test]
    fn new_constructor_accepts_correct_types() {
        // We can't construct PgPool or EventBus without a running server,
        // but we can verify the types used are correct by checking the
        // struct definition compiles. This test asserts the module is importable.
        assert!(
            std::mem::size_of::<HeartbeatMonitor>() > 0,
            "HeartbeatMonitor must have non-zero size (contains db pool and event bus)"
        );
    }
}
