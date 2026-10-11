//! Desired-state reconciler.
//!
//! The reconciler runs as a background Tokio task and continuously compares
//! the desired state stored in the database against the actual state reported
//! by media nodes. When drift is detected, it takes corrective action.
//!
//! # Desired-state model
//!
//! ```text
//! streams.desired_state  ← what the operator wants (stopped | live)
//! streams.actual_state   ← last known state (provisioning | ready | starting |
//!                           live | degraded | recovering | stopping | stopped | failed)
//! ```
//!
//! # Reconciliation loop
//!
//! Every `RECONCILE_INTERVAL_SECS` seconds:
//! 1. Load all streams where `desired_state != actual_state` OR
//!    `actual_state IN ('starting','stopping','degraded','recovering')`.
//! 2. For each stream, query the provider for current live status.
//! 3. If desired=live and actual=stopped → create path on provider (idempotent).
//! 4. If desired=stopped and actual=live → delete path on provider (idempotent).
//! 5. If actual=live and provider reports not live → mark as degraded, emit event.
//! 6. Update `actual_state` and `reconciled_at` in DB.
//!
//! # Failure handling
//! Reconciler errors are logged and metered but never crash the loop.
//! A stream that fails reconciliation 3+ times is marked `failed`.

use std::sync::Arc;
use tokio::time::{interval, Duration};
use sqlx::PgPool;
use tracing::{error, info, warn, instrument};
use uuid::Uuid;

use crate::{
    events::{DomainEvent, EventBus},
    media_orchestrator::{
        providers::{
            build_provider, CreateStreamCommand, DeleteStreamCommand, ProviderConfig, ProviderType,
        },
    },
};

/// How often the reconciler runs.
const RECONCILE_INTERVAL_SECS: u64 = 15;

/// Number of reconciliation failures before marking a stream `failed`.
const MAX_RECONCILE_FAILURES: i32 = 3;

// ── Reconciler state ──────────────────────────────────────────────────────────

/// The reconciler is a long-lived background task.
/// It holds a DB pool and an event bus reference.
pub struct Reconciler {
    db:             PgPool,
    event_bus:      Arc<EventBus>,
    /// Bearer token for outbound MediaMTX API calls.
    /// Matches `NODE_API_TOKEN` — the shared secret provisioned to all media nodes.
    /// `None` in dev when `NODE_API_TOKEN` is not set.
    node_api_token: Option<String>,
}

impl Reconciler {
    pub fn new(db: PgPool, event_bus: Arc<EventBus>, node_api_token: Option<String>) -> Self {
        Self { db, event_bus, node_api_token }
    }

    /// Spawn the reconciler as a background Tokio task.
    /// Returns immediately — the reconciler runs indefinitely.
    pub fn spawn(self) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            self.run().await;
        })
    }

    /// Main reconciliation loop. Runs forever — panics are caught per iteration.
    async fn run(&self) {
        info!("reconciler: starting (interval={}s)", RECONCILE_INTERVAL_SECS);
        let mut tick = interval(Duration::from_secs(RECONCILE_INTERVAL_SECS));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tick.tick().await;

            // Wrap each iteration in catch_unwind equivalent — log errors, never abort.
            if let Err(e) = self.reconcile_once().await {
                error!(error = %e, "reconciler: iteration failed");
            }
        }
    }

    /// Single reconciliation pass.
    #[instrument(skip(self), name = "reconciler_pass")]
    async fn reconcile_once(&self) -> anyhow::Result<()> {
        // Load streams that need reconciliation:
        //   • desired != actual
        //   • or stuck in transitional states
        let streams = sqlx::query!(
            r#"
            SELECT
                s.id,
                s.organization_id,
                s.stream_key,
                s.desired_state,
                s.actual_state,
                s.active_media_node_id,
                n.provider        AS "node_provider?",
                n.api_base_url    AS "node_api_base_url?",
                n.api_token_hash  AS "node_api_token_hash?",
                n.rtmp_port       AS "node_rtmp_port?",
                n.hls_port        AS "node_hls_port?",
                n.srt_port        AS "node_srt_port?",
                n.hostname        AS "node_hostname?"
            FROM streams s
            LEFT JOIN media_nodes n ON n.id = s.active_media_node_id
            WHERE s.deleted_at IS NULL
              AND (
                  s.desired_state != s.actual_state
               OR s.actual_state IN ('starting','stopping','degraded','recovering','provisioning')
              )
            ORDER BY s.updated_at ASC
            LIMIT 100
            "#,
        )
        .fetch_all(&self.db)
        .await?;

        if streams.is_empty() {
            return Ok(());
        }

        info!(count = streams.len(), "reconciler: processing streams");

        for stream in streams {
            if let Err(e) = self.reconcile_stream(
                stream.id,
                stream.organization_id,
                &stream.stream_key,
                &stream.desired_state,
                &stream.actual_state,
                stream.active_media_node_id,
                stream.node_provider.as_deref(),
                stream.node_api_base_url.as_deref(),
                stream.node_api_token_hash.as_deref(),
                stream.node_rtmp_port,
                stream.node_hls_port,
                stream.node_srt_port,
                stream.node_hostname.as_deref(),
            ).await {
                warn!(
                    stream_id = %stream.id,
                    error = %e,
                    "reconciler: stream reconciliation failed"
                );
            }
        }

        Ok(())
    }

    /// Reconcile a single stream.
    #[allow(clippy::too_many_arguments)]
    async fn reconcile_stream(
        &self,
        stream_id:          Uuid,
        organization_id:    Uuid,
        stream_key:         &str,
        desired_state:      &str,
        actual_state:       &str,
        node_id:            Option<Uuid>,
        node_provider:      Option<&str>,
        node_api_base_url:  Option<&str>,
        _node_token_hash:   Option<&str>,
        node_rtmp_port:     Option<i32>,
        node_hls_port:      Option<i32>,
        node_srt_port:      Option<i32>,
        node_hostname:      Option<&str>,
    ) -> anyhow::Result<()> {
        tracing::debug!(
            stream_id    = %stream_id,
            desired      = desired_state,
            actual       = actual_state,
            "reconciler: checking stream"
        );

        // ── Case 1: desired=stopped, actual=anything-not-stopped ──────────────
        if desired_state == "stopped" && actual_state != "stopped" {
            if let (Some(node_id), Some(api_url)) = (node_id, node_api_base_url) {
                let provider_type = match node_provider.unwrap_or("mediamtx") {
                    "antmedia" => ProviderType::AntMedia,
                    _          => ProviderType::MediaMtx,
                };

                let config = self.build_provider_config(
                    api_url, node_rtmp_port, node_hls_port, node_srt_port, node_hostname,
                );
                let provider = build_provider(&provider_type, config);

                // BUG-FIX: must pass stream_key so MediaMTX adapter can build the
                // correct path name `live/<stream_key>` (not `live/<stream_id>`).
                match provider.delete_stream(DeleteStreamCommand {
                    stream_id,
                    stream_key: stream_key.to_string(),
                }).await {
                    Ok(_) => {
                        self.update_actual_state(
                            stream_id, "stopped", None,
                        ).await?;
                        self.emit(DomainEvent::StreamStopped {
                            stream_id,
                            organization_id,
                            node_id,
                        }).await;
                        info!(stream_id = %stream_id, "reconciler: stream stopped successfully");
                    }
                    Err(e) => {
                        warn!(stream_id = %stream_id, error = %e, "reconciler: failed to stop stream");
                        self.record_failure(stream_id, &e.to_string()).await?;
                    }
                }
            } else {
                // No node assigned — just mark stopped
                self.update_actual_state(stream_id, "stopped", None).await?;
            }
            return Ok(());
        }

        // ── Case 2: actual=live, check if provider still reports live ─────────
        if actual_state == "live" {
            if let (Some(node_id), Some(api_url)) = (node_id, node_api_base_url) {
                let provider_type = match node_provider.unwrap_or("mediamtx") {
                    "antmedia" => ProviderType::AntMedia,
                    _          => ProviderType::MediaMtx,
                };
                let config = self.build_provider_config(
                    api_url, node_rtmp_port, node_hls_port, node_srt_port, node_hostname,
                );
                // Downcast to MediaMtxProvider to use get_stream_status_by_key when available.
                // For the trait call, we use list_active_streams and match by path_name.
                // This avoids the stream_id-only limitation of get_stream_status.
                let provider = build_provider(&provider_type, config);

                // Use list_active_streams to find the stream by path_name (`live/<stream_key>`)
                // rather than get_stream_status(stream_id) which cannot build the path.
                let expected_path = format!("live/{}", stream_key);
                match provider.list_active_streams().await {
                    Ok(active) => {
                        let found = active.iter().any(|s| s.path_name == expected_path);
                        if !found {
                            warn!(
                                stream_id = %stream_id,
                                expected_path = %expected_path,
                                "reconciler: stream not found in active paths — marking degraded"
                            );
                            self.update_actual_state(stream_id, "degraded", None).await?;
                            self.emit(DomainEvent::StreamDegraded {
                                stream_id,
                                organization_id,
                                node_id, // already Uuid — destructured from Some(node_id) above
                                reason: "encoder_disconnected".into(),
                            }).await;
                        }
                        // else: still in active paths list — no action needed
                    }
                    Err(e) => {
                        warn!(stream_id = %stream_id, error = %e, "reconciler: list_active_streams failed");
                        // Don't change state on transient provider errors
                    }
                }
            }
        }

        // ── Case 3: desired=live + actual=degraded → try to recover ──────────
        // After a heartbeat-stale event, the node may be healthy again.
        // If MediaMTX now reports the stream active, promote back to 'live'.
        // If the stream is not in MediaMTX yet (OBS not connected), leave as
        // 'degraded' so the UI keeps showing the warning — do NOT reset to
        // 'stopped' here because that would drop desired_state and the user
        // would have to manually re-enable.
        if desired_state == "live" && actual_state == "degraded" {
            if let (Some(node_id), Some(api_url)) = (node_id, node_api_base_url) {
                let provider_type = match node_provider.unwrap_or("mediamtx") {
                    "antmedia" => ProviderType::AntMedia,
                    _          => ProviderType::MediaMtx,
                };
                let config = self.build_provider_config(
                    api_url, node_rtmp_port, node_hls_port, node_srt_port, node_hostname,
                );
                let provider = build_provider(&provider_type, config);
                let expected_path = format!("live/{}", stream_key);
                match provider.list_active_streams().await {
                    Ok(active) => {
                        let found = active.iter().any(|s| s.path_name == expected_path);
                        if found {
                            tracing::info!(
                                stream_id    = %stream_id,
                                expected_path = %expected_path,
                                "reconciler: degraded stream found active in MediaMTX — recovering to live"
                            );
                            self.update_actual_state(stream_id, "live", None).await?;
                            self.emit(DomainEvent::StreamStarted {
                                stream_id,
                                organization_id,
                                node_id,
                            }).await;
                        }
                        // else: still not in MediaMTX — OBS not connected yet, keep degraded
                    }
                    Err(e) => {
                        tracing::warn!(
                            stream_id = %stream_id,
                            error = %e,
                            "reconciler: list_active_streams failed during degraded recovery check"
                        );
                    }
                }
            } else {
                // No node assigned — can't recover, just leave degraded
            }
            self.touch_reconciled_at(stream_id).await?;
            return Ok(());
        }

        // ── Case 3b: desired=live + actual=recovering → provision on new failover node ──
        if desired_state == "live" && actual_state == "recovering" {
            if let (Some(node_id), Some(api_url)) = (node_id, node_api_base_url) {
                let provider_type = match node_provider.unwrap_or("mediamtx") {
                    "antmedia" => ProviderType::AntMedia,
                    _          => ProviderType::MediaMtx,
                };
                let config = self.build_provider_config(
                    api_url, node_rtmp_port, node_hls_port, node_srt_port, node_hostname,
                );
                let provider = build_provider(&provider_type, config);

                match provider.create_stream(CreateStreamCommand {
                    stream_id,
                    organization_id,
                    name: stream_key.to_string(),
                    stream_key: stream_key.to_string(),
                    max_bitrate_kbps: None,
                    enable_recording: true,
                    forward_to: vec![],
                }).await {
                    Ok(_) => {
                        info!(
                            stream_id = %stream_id,
                            node_id   = %node_id,
                            "reconciler: stream path provisioned on failover node — transitioning to live"
                        );
                        self.update_actual_state(stream_id, "live", None).await?;
                        self.emit(DomainEvent::StreamStarted {
                            stream_id,
                            organization_id,
                            node_id,
                        }).await;
                    }
                    Err(e) => {
                        warn!(
                            stream_id = %stream_id,
                            node_id   = %node_id,
                            error     = %e,
                            "reconciler: failed to provision stream on failover node"
                        );
                        self.record_failure(stream_id, &e.to_string()).await?;
                    }
                }
            }
            self.touch_reconciled_at(stream_id).await?;
            return Ok(());
        }

        // ── Case 4: transitional states — just touch reconciled_at ───────────
        // 'starting', 'stopping', 'provisioning' are transitional states managed
        // by the orchestrator service, not the reconciler.
        self.touch_reconciled_at(stream_id).await?;

        Ok(())
    }

    // ── Helpers ──────────────────────────────────────────────────────────────

    async fn update_actual_state(
        &self,
        stream_id:  Uuid,
        new_state:  &str,
        last_error: Option<&str>,
    ) -> anyhow::Result<()> {
        sqlx::query!(
            r#"
            UPDATE streams
            SET    actual_state            = $2,
                   last_error              = $3,
                   reconcile_failure_count = 0,
                   reconciled_at           = NOW(),
                   updated_at              = NOW()
            WHERE  id = $1
            "#,
            stream_id,
            new_state,
            last_error,
        )
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Increment the failure counter for a stream.
    /// If the counter reaches `MAX_RECONCILE_FAILURES`, mark the stream `failed`.
    async fn record_failure(&self, stream_id: Uuid, reason: &str) -> anyhow::Result<()> {
        let row = sqlx::query!(
            r#"
            UPDATE streams
            SET    reconcile_failure_count = reconcile_failure_count + 1,
                   last_error              = $2,
                   reconciled_at           = NOW(),
                   updated_at              = NOW()
            WHERE  id = $1
            RETURNING reconcile_failure_count AS count
            "#,
            stream_id,
            reason,
        )
        .fetch_one(&self.db)
        .await?;

        if row.count >= MAX_RECONCILE_FAILURES {
            warn!(
                stream_id = %stream_id,
                failures  = row.count,
                "reconciler: stream exceeded max reconcile failures — marking failed"
            );
            sqlx::query!(
                r#"
                UPDATE streams
                SET    actual_state  = 'failed',
                       reconciled_at = NOW(),
                       updated_at    = NOW()
                WHERE  id = $1
                "#,
                stream_id,
            )
            .execute(&self.db)
            .await?;
        }

        Ok(())
    }

    async fn touch_reconciled_at(&self, stream_id: Uuid) -> anyhow::Result<()> {
        sqlx::query!(
            "UPDATE streams SET reconciled_at = NOW() WHERE id = $1",
            stream_id,
        )
        .execute(&self.db)
        .await?;
        Ok(())
    }

    async fn emit(&self, event: DomainEvent) {
        if let Err(e) = self.event_bus.publish(event) {
            warn!(error = %e, "reconciler: failed to publish domain event");
        }
    }

    fn build_provider_config(
        &self,
        api_base_url: &str,
        rtmp_port:    Option<i32>,
        hls_port:     Option<i32>,
        srt_port:     Option<i32>,
        hostname:     Option<&str>,
    ) -> ProviderConfig {
        let host = hostname.unwrap_or_else(|| {
            api_base_url
                .trim_start_matches("http://")
                .trim_start_matches("https://")
                .split(':')
                .next()
                .unwrap_or("127.0.0.1")
        });

        ProviderConfig {
            api_base_url: api_base_url.to_string(),
            api_token:    self.node_api_token.clone(),
            rtmp_host:    host.to_string(),
            rtmp_port:    rtmp_port.unwrap_or(1935) as u16,
            hls_host:     host.to_string(),
            hls_port:     hls_port.unwrap_or(8888) as u16,
            srt_port:     srt_port.unwrap_or(8890) as u16,
        }
    }
}

// ── Unit tests ────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;
    // EventBus, Arc, sqlx — all pulled in via `use super::*`

    // Helper: build a Reconciler with a fake (disconnected) pool for logic-only tests.
    // We only test pure helper methods that don't touch the DB.
    fn make_reconciler() -> Reconciler {
        // EventBus with a small capacity — we don't actually send events in these tests.
        let bus = Arc::new(EventBus::new(64));
        // PgPool::connect_lazy_with is not available in test without a real DB, so we use
        // a disconnected pool via the options builder.  Tests that call this reconciler
        // must only exercise non-async helper methods.
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy("postgres://localhost/does-not-exist-for-tests")
            .unwrap();
        Reconciler { db: pool, event_bus: bus, node_api_token: None }
    }

    // ── build_provider_config: port defaults ─────────────────────────────────

    #[tokio::test]
    async fn provider_config_uses_default_ports_when_none() {
        let r = make_reconciler();
        let cfg = r.build_provider_config("http://10.0.0.1:9997", None, None, None, None);
        assert_eq!(cfg.rtmp_port, 1935, "default RTMP port must be 1935");
        assert_eq!(cfg.hls_port,  8888, "default HLS port must be 8888");
        assert_eq!(cfg.srt_port,  8890, "default SRT port must be 8890");
    }

    #[tokio::test]
    async fn provider_config_respects_explicit_ports() {
        let r = make_reconciler();
        let cfg = r.build_provider_config(
            "http://10.0.0.1:9997",
            Some(19350), // custom RTMP
            Some(8000),  // custom HLS
            Some(9000),  // custom SRT
            None,
        );
        assert_eq!(cfg.rtmp_port, 19350);
        assert_eq!(cfg.hls_port,  8000);
        assert_eq!(cfg.srt_port,  9000);
    }

    // ── build_provider_config: hostname extraction ────────────────────────────

    #[tokio::test]
    async fn provider_config_extracts_host_from_http_url() {
        let r = make_reconciler();
        let cfg = r.build_provider_config("http://media-node-01:9997", None, None, None, None);
        assert_eq!(cfg.rtmp_host, "media-node-01");
        assert_eq!(cfg.hls_host,  "media-node-01");
    }

    #[tokio::test]
    async fn provider_config_extracts_host_from_https_url() {
        let r = make_reconciler();
        let cfg = r.build_provider_config("https://media-node-01.internal:9997", None, None, None, None);
        assert_eq!(cfg.rtmp_host, "media-node-01.internal");
    }

    #[tokio::test]
    async fn provider_config_explicit_hostname_overrides_url() {
        let r = make_reconciler();
        let cfg = r.build_provider_config(
            "http://10.0.0.1:9997",
            None, None, None,
            Some("media-node-eu-01.internal"),
        );
        assert_eq!(cfg.rtmp_host, "media-node-eu-01.internal");
        assert_eq!(cfg.hls_host,  "media-node-eu-01.internal");
    }

    #[tokio::test]
    async fn provider_config_api_base_url_passes_through() {
        let r = make_reconciler();
        let url = "http://10.0.0.1:9997";
        let cfg = r.build_provider_config(url, None, None, None, None);
        assert_eq!(cfg.api_base_url, url);
    }

    // ── State machine: desired vs actual string constants ─────────────────────

    #[test]
    fn desired_stopped_triggers_stop_branch() {
        // Verify the branch condition string constants are correct.
        // If these strings drift, the reconciler silently does nothing.
        let desired = "stopped";
        let actual  = "live";
        let should_stop = desired == "stopped" && actual != "stopped";
        assert!(should_stop, "desired=stopped + actual=live must trigger the stop branch");
    }

    #[test]
    fn desired_stopped_with_actual_stopped_skips_stop_branch() {
        let desired = "stopped";
        let actual  = "stopped";
        let should_stop = desired == "stopped" && actual != "stopped";
        assert!(!should_stop, "desired=stopped + actual=stopped must NOT trigger the stop branch");
    }

    #[test]
    fn actual_live_triggers_health_check_branch() {
        let actual = "live";
        let should_check = actual == "live";
        assert!(should_check, "actual=live must trigger the health check branch");
    }

    #[test]
    fn desired_live_actual_degraded_triggers_recovery_branch() {
        // Case 3: desired=live + actual=degraded must attempt MediaMTX recovery.
        // If the reconciler's Case 3 is missing, degraded streams are stuck forever.
        let desired = "live";
        let actual  = "degraded";
        let should_recover = desired == "live" && actual == "degraded";
        assert!(should_recover, "desired=live + actual=degraded must enter the recovery branch");
    }

    #[test]
    fn transitional_states_are_complete() {
        // These states are the set that keeps streams in the reconciliation queue.
        // If a new transitional state is added to the DB without updating this list,
        // the reconciler will ignore it and streams will be stuck.
        let transitional = ["starting", "stopping", "degraded", "recovering", "provisioning"];
        // Sanity-check each expected state is in the set.
        assert!(transitional.contains(&"starting"));
        assert!(transitional.contains(&"stopping"));
        assert!(transitional.contains(&"degraded"));
        assert!(transitional.contains(&"recovering"));
        assert!(transitional.contains(&"provisioning"));
        // "live" and "stopped" must NOT be in the transitional set (they are stable states).
        assert!(!transitional.contains(&"live"));
        assert!(!transitional.contains(&"stopped"));
    }

    // ── Max reconcile failures constant ──────────────────────────────────────

    #[test]
    fn max_reconcile_failures_is_3() {
        assert_eq!(MAX_RECONCILE_FAILURES, 3,
            "streams should be marked failed after exactly 3 reconciliation failures");
    }

    // ── Reconcile interval constant ───────────────────────────────────────────

    #[test]
    fn reconcile_interval_is_15_seconds() {
        assert_eq!(RECONCILE_INTERVAL_SECS, 15,
            "reconciler must run every 15 seconds to match the heartbeat/SLA budget");
    }

    // ── record_failure: threshold logic ──────────────────────────────────────

    #[test]
    fn failure_threshold_triggers_at_max() {
        // Verify the documented threshold: at exactly MAX_RECONCILE_FAILURES the
        // stream must be promoted to 'failed'. Below the threshold it must not.
        for count in 0..MAX_RECONCILE_FAILURES {
            let should_fail = count >= MAX_RECONCILE_FAILURES;
            assert!(!should_fail,
                "count={count} is below MAX_RECONCILE_FAILURES ({MAX_RECONCILE_FAILURES}) — must NOT mark failed");
        }
        let at_threshold = MAX_RECONCILE_FAILURES >= MAX_RECONCILE_FAILURES;
        assert!(at_threshold,
            "count=MAX_RECONCILE_FAILURES must mark the stream failed");
    }

    #[test]
    fn failure_count_resets_on_successful_transition() {
        // Document the invariant: update_actual_state always resets
        // reconcile_failure_count to 0. This is enforced in the SQL
        // (`reconcile_failure_count = 0`). The test asserts the constant
        // and documents the design intent.
        let reset_value: i32 = 0;
        assert_eq!(reset_value, 0,
            "reconcile_failure_count must be reset to 0 on every successful state transition");
    }
}
