//! Autoscaler service: queue-driven dynamic burst VM lifecycle management.
//!
//! Monitored Queues:
//! - `ct:queue:clip-transcode-heavy`: Long/heavy jobs (>10m clips). Triggers high-CPU burst VM immediately.
//! - `ct:queue:clip-transcode`: Standard CPU transcode queue. Triggers burst VM if queue depth > 10.
//!
//! Scaling Invariants:
//! 1. Scale-up cooldown: Do not launch more than 1 VM every `scale_up_cooldown_secs` (default 3 min).
//! 2. Max burst ceiling: Never exceed `max_burst_vms` (default 3).
//! 3. Scale-down idle timer: Keep burst VM alive until all monitored queues remain 0 for `scale_down_idle_secs` (default 10 min).
//!
//! # Restart-safety
//! Active burst VM IDs are persisted to Redis under `ct:autoscaler:active_vms`
//! (a Redis set) on every scale-up and scale-down. On startup, the service
//! rehydrates its in-memory list from Redis so it does not orphan VMs across
//! restarts. `created_at` and `last_scale_up` are not stored (non-critical timing
//! state); the cooldown window is skipped once after a restart, which is
//! acceptable to avoid the much worse problem of untracked running VMs.

pub mod config;
pub mod cloud_provider;

use std::sync::Arc;
use std::time::{Duration, Instant};
use anyhow::Result;
use redis::AsyncCommands;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

pub use config::AutoscalerConfig;
pub use cloud_provider::{CloudProvider, CreateInstanceRequest, MockCloudProvider, VultrProvider, HetznerProvider};

const QUEUE_TRANSCODE_HEAVY: &str = "ct:queue:clip-transcode-heavy";
const QUEUE_TRANSCODE:       &str = "ct:queue:clip-transcode";

/// Redis key that persists active burst VM IDs across restarts.
/// Stored as a Redis Set: SADD / SREM / SMEMBERS.
const ACTIVE_VMS_REDIS_KEY: &str = "ct:autoscaler:active_vms";

#[derive(Debug, Clone)]
pub struct ActiveBurstVm {
    pub instance_id: String,
    pub pool_type:   String,
    /// Wall-clock creation time. Approximate after a restart (set to `Instant::now()`
    /// for rehydrated VMs — they skip one cooldown window, which is acceptable).
    pub created_at:  Instant,
}

#[derive(Debug, Default)]
struct AutoscalerState {
    active_vms:         Vec<ActiveBurstVm>,
    last_scale_up:      Option<Instant>,
    queues_empty_since: Option<Instant>,
}

#[derive(Clone)]
pub struct AutoscalerService {
    redis:    redis::Client,
    provider: Arc<dyn CloudProvider>,
    config:   AutoscalerConfig,
    state:    Arc<Mutex<AutoscalerState>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReconcileAction {
    ScaledUp { instance_id: String, pool_type: String },
    ScaledDown { instance_id: String },
    NoAction { reason: &'static str },
}

impl AutoscalerService {
    pub fn new(
        redis: redis::Client,
        provider: Arc<dyn CloudProvider>,
        config: AutoscalerConfig,
    ) -> Self {
        Self {
            redis,
            provider,
            config,
            state: Arc::new(Mutex::new(AutoscalerState::default())),
        }
    }

    /// Rehydrate active VM list from Redis on startup.
    ///
    /// This ensures that VMs launched before a restart are not orphaned.
    /// Each entry in the Redis set is stored as `{instance_id}:{pool_type}`.
    async fn rehydrate_from_redis(&self) {
        let mut conn = match self.redis.get_async_connection().await {
            Ok(c) => c,
            Err(e) => {
                warn!(error = %e, "autoscaler: failed to connect to Redis for rehydration — starting with empty VM list");
                return;
            }
        };

        let members: Vec<String> = match conn.smembers(ACTIVE_VMS_REDIS_KEY).await {
            Ok(m) => m,
            Err(e) => {
                warn!(error = %e, "autoscaler: SMEMBERS failed — starting with empty VM list");
                return;
            }
        };

        if members.is_empty() {
            return;
        }

        let mut state = self.state.lock().await;
        let now = Instant::now();
        for entry in &members {
            // Format: "{instance_id}:{pool_type}"
            let (instance_id, pool_type) = match entry.split_once(':') {
                Some((id, pt)) => (id.to_string(), pt.to_string()),
                None => {
                    warn!(entry = %entry, "autoscaler: malformed Redis VM entry — skipping");
                    continue;
                }
            };
            info!(instance_id = %instance_id, pool_type = %pool_type, "autoscaler: rehydrated burst VM from Redis");
            state.active_vms.push(ActiveBurstVm {
                instance_id,
                pool_type,
                created_at: now, // approximate — acceptable post-restart
            });
        }
        info!(count = state.active_vms.len(), "autoscaler: rehydrated {} burst VM(s) from Redis", state.active_vms.len());
    }

    /// Persist a newly launched VM ID to Redis.
    async fn persist_vm_added(&self, instance_id: &str, pool_type: &str) {
        let entry = format!("{}:{}", instance_id, pool_type);
        match self.redis.get_async_connection().await {
            Ok(mut conn) => {
                if let Err(e) = conn.sadd::<_, _, ()>(ACTIVE_VMS_REDIS_KEY, &entry).await {
                    warn!(error = %e, instance_id = %instance_id, "autoscaler: failed to persist VM to Redis");
                }
            }
            Err(e) => {
                warn!(error = %e, instance_id = %instance_id, "autoscaler: Redis unavailable — VM not persisted (restart may orphan it)");
            }
        }
    }

    /// Remove a destroyed VM ID from Redis.
    async fn persist_vm_removed(&self, instance_id: &str, pool_type: &str) {
        let entry = format!("{}:{}", instance_id, pool_type);
        match self.redis.get_async_connection().await {
            Ok(mut conn) => {
                if let Err(e) = conn.srem::<_, _, ()>(ACTIVE_VMS_REDIS_KEY, &entry).await {
                    warn!(error = %e, instance_id = %instance_id, "autoscaler: failed to remove VM from Redis");
                }
            }
            Err(e) => {
                warn!(error = %e, instance_id = %instance_id, "autoscaler: Redis unavailable — VM removal not persisted");
            }
        }
    }

    /// Factory from environment configuration.
    pub fn from_env(redis: redis::Client) -> Option<Self> {
        let config = AutoscalerConfig::from_env();
        if !config.enabled {
            info!("autoscaler: disabled (AUTOSCALE_ENABLED=false)");
            return None;
        }

        let provider: Arc<dyn CloudProvider> = match config.provider.as_str() {
            "vultr" => {
                if config.api_key.is_empty() {
                    warn!("autoscaler: provider=vultr but VULTR_API_KEY is empty — falling back to mock");
                    Arc::new(MockCloudProvider::new())
                } else {
                    Arc::new(VultrProvider::new(config.api_key.clone()))
                }
            }
            "hetzner" => {
                if config.api_key.is_empty() {
                    warn!("autoscaler: provider=hetzner but HETZNER_API_TOKEN is empty — falling back to mock");
                    Arc::new(MockCloudProvider::new())
                } else {
                    Arc::new(HetznerProvider::new(config.api_key.clone()))
                }
            }
            _ => Arc::new(MockCloudProvider::new()),
        };

        // Warn if snapshot_id is missing for real providers — burst VMs will boot
        // a blank OS image and won't have the worker stack pre-installed.
        if config.snapshot_id.is_none() && config.provider != "mock" {
            warn!(
                provider = %config.provider,
                "autoscaler: AUTOSCALE_WORKER_SNAPSHOT_ID is not set. \
                 Burst VMs will boot a blank OS image and cannot run worker jobs. \
                 Build a snapshot with Docker + clippingtool-worker and set this variable."
            );
        }

        info!(
            provider   = %config.provider,
            region     = %config.region,
            heavy_plan = %config.heavy_plan,
            max_burst  = config.max_burst_vms,
            has_snapshot = config.snapshot_id.is_some(),
            "autoscaler: initialized"
        );

        Some(Self::new(redis, provider, config))
    }

    /// Spawn the continuous background autoscaler loop.
    /// Rehydrates VM state from Redis before entering the reconciliation loop.
    pub fn spawn(self) -> JoinHandle<()> {
        tokio::spawn(async move {
            info!("autoscaler: loop started");

            // Rehydrate persisted VM list before first reconciliation tick.
            self.rehydrate_from_redis().await;

            let mut interval = tokio::time::interval(Duration::from_secs(self.config.poll_interval_secs));

            loop {
                interval.tick().await;

                if let Err(e) = self.reconcile_step().await {
                    error!(error = %e, "autoscaler: reconciliation step failed");
                }
            }
        })
    }

    /// Single reconciliation tick: inspects queues and scales up/down.
    pub async fn reconcile_step(&self) -> Result<ReconcileAction> {
        let mut conn = self.redis.get_async_connection().await?;

        // 1. Fetch queue lengths
        let heavy_len: usize = conn.llen(QUEUE_TRANSCODE_HEAVY).await.unwrap_or(0);
        let transcode_len: usize = conn.llen(QUEUE_TRANSCODE).await.unwrap_or(0);

        let mut state = self.state.lock().await;
        let now = Instant::now();

        // ── 2. SCALE-UP EVALUATION ───────────────────────────────────────────
        // Heavy jobs take top precedence
        let needs_heavy_burst = heavy_len > 0;
        let needs_standard_burst = transcode_len >= 10;

        if needs_heavy_burst || needs_standard_burst {
            state.queues_empty_since = None; // Reset idle timer

            let pool_type = if needs_heavy_burst { "heavy" } else { "cpu" };

            // Check max burst ceiling
            if state.active_vms.len() >= self.config.max_burst_vms {
                return Ok(ReconcileAction::NoAction { reason: "max_burst_vms_reached" });
            }

            // Check scale-up cooldown
            if let Some(last_up) = state.last_scale_up {
                if now.duration_since(last_up) < Duration::from_secs(self.config.scale_up_cooldown_secs) {
                    return Ok(ReconcileAction::NoAction { reason: "scale_up_in_cooldown" });
                }
            }

            // Trigger burst VM creation
            info!(
                heavy_depth = heavy_len,
                transcode_depth = transcode_len,
                pool_type = %pool_type,
                "autoscaler: triggering burst VM launch"
            );

            let req = CreateInstanceRequest {
                label: format!("ct-burst-{}-{}", pool_type, uuid::Uuid::new_v4().to_string()[..8].to_string()),
                region: self.config.region.clone(),
                plan: self.config.heavy_plan.clone(),
                snapshot_id: self.config.snapshot_id.clone(),
                pool_type: pool_type.to_string(),
                user_data: None,
            };

            let instance = self.provider.create_instance(req).await?;

            state.active_vms.push(ActiveBurstVm {
                instance_id: instance.id.clone(),
                pool_type: pool_type.to_string(),
                created_at: now,
            });
            state.last_scale_up = Some(now);

            // Persist to Redis so a restart doesn't orphan this VM.
            drop(state); // release lock before async Redis call
            self.persist_vm_added(&instance.id, pool_type).await;

            return Ok(ReconcileAction::ScaledUp {
                instance_id: instance.id,
                pool_type: pool_type.to_string(),
            });
        }

        // ── 3. SCALE-DOWN EVALUATION ─────────────────────────────────────────
        if heavy_len == 0 && transcode_len == 0 {
            if state.active_vms.is_empty() {
                state.queues_empty_since = None;
                return Ok(ReconcileAction::NoAction { reason: "queues_empty_no_active_vms" });
            }

            let empty_since = state.queues_empty_since.get_or_insert(now);
            let idle_duration = now.duration_since(*empty_since);

            if idle_duration >= Duration::from_secs(self.config.scale_down_idle_secs) {
                // Destroy the oldest active burst VM
                let vm_to_destroy = state.active_vms.remove(0);
                info!(
                    instance_id = %vm_to_destroy.instance_id,
                    idle_secs = idle_duration.as_secs(),
                    "autoscaler: terminating idle burst VM"
                );

                // Reset timer before async operations
                state.queues_empty_since = Some(now);
                drop(state); // release lock before async calls

                if let Err(e) = self.provider.destroy_instance(&vm_to_destroy.instance_id).await {
                    warn!(error = %e, instance_id = %vm_to_destroy.instance_id, "failed to destroy burst VM");
                }

                // Remove from Redis so a restart doesn't re-count this VM.
                self.persist_vm_removed(&vm_to_destroy.instance_id, &vm_to_destroy.pool_type).await;

                return Ok(ReconcileAction::ScaledDown {
                    instance_id: vm_to_destroy.instance_id,
                });
            } else {
                return Ok(ReconcileAction::NoAction { reason: "scale_down_idle_timer_running" });
            }
        }

        Ok(ReconcileAction::NoAction { reason: "load_within_normal_limits" })
    }
}

// ── TESTS ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_autoscaler_config_defaults() {
        let cfg = AutoscalerConfig::from_env();
        assert_eq!(cfg.poll_interval_secs, 15);
        assert_eq!(cfg.max_burst_vms, 3);
        assert_eq!(cfg.scale_up_cooldown_secs, 180);
        assert_eq!(cfg.scale_down_idle_secs, 600);
    }

    #[tokio::test]
    async fn test_mock_cloud_provider_lifecycle() {
        let provider = MockCloudProvider::new();
        assert_eq!(provider.count().await, 0);

        let req = CreateInstanceRequest {
            label: "test-burst".to_string(),
            region: "bom".to_string(),
            plan: "vhp-8c-16gb".to_string(),
            snapshot_id: None,
            pool_type: "heavy".to_string(),
            user_data: None,
        };

        let inst = provider.create_instance(req).await.unwrap();
        assert_eq!(provider.count().await, 1);
        assert_eq!(inst.status, "running");

        provider.destroy_instance(&inst.id).await.unwrap();
        assert_eq!(provider.count().await, 0);
    }
}
