//! Autoscaler configuration.

use std::env;

#[derive(Debug, Clone)]
pub struct AutoscalerConfig {
    /// Whether the autoscaler loop is enabled. Default: false.
    pub enabled: bool,
    /// Cloud provider backend: "vultr", "hetzner", or "mock" (for testing/dev).
    pub provider: String,
    /// API bearer token / key for the cloud provider.
    pub api_key: String,
    /// Target cloud region for burst VMs. Default: "bom" (Vultr Mumbai) or "fsn1" (Hetzner).
    pub region: String,
    /// Instance hardware plan for heavy workers. Default: "vhp-8c-16gb".
    pub heavy_plan: String,
    /// Pre-baked golden snapshot ID containing Docker + clippingtool-worker.
    pub snapshot_id: Option<String>,
    /// Queue poll interval in seconds. Default: 15.
    pub poll_interval_secs: u64,
    /// Cooldown between new VM creations in seconds. Default: 180 (3 min).
    pub scale_up_cooldown_secs: u64,
    /// Sustained idle duration before destroying a burst VM in seconds. Default: 600 (10 min).
    pub scale_down_idle_secs: u64,
    /// Maximum concurrent burst VMs allowed. Default: 3.
    pub max_burst_vms: usize,
}

impl AutoscalerConfig {
    pub fn from_env() -> Self {
        let enabled = env::var("AUTOSCALE_ENABLED")
            .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
            .unwrap_or(false);

        let provider = env::var("AUTOSCALE_PROVIDER")
            .unwrap_or_else(|_| "mock".to_string())
            .to_lowercase();

        let api_key = env::var("VULTR_API_KEY")
            .or_else(|_| env::var("HETZNER_API_TOKEN"))
            .or_else(|_| env::var("AUTOSCALE_API_KEY"))
            .unwrap_or_default();

        let region = env::var("AUTOSCALE_REGION").unwrap_or_else(|_| "bom".to_string());
        let heavy_plan = env::var("AUTOSCALE_HEAVY_PLAN").unwrap_or_else(|_| "vhp-8c-16gb".to_string());
        let snapshot_id = env::var("AUTOSCALE_WORKER_SNAPSHOT_ID").ok();

        let poll_interval_secs = env::var("AUTOSCALE_POLL_INTERVAL_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(15);

        let scale_up_cooldown_secs = env::var("AUTOSCALE_SCALE_UP_COOLDOWN_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(180);

        let scale_down_idle_secs = env::var("AUTOSCALE_SCALE_DOWN_IDLE_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(600);

        let max_burst_vms = env::var("AUTOSCALE_MAX_BURST_VMS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(3);

        Self {
            enabled,
            provider,
            api_key,
            region,
            heavy_plan,
            snapshot_id,
            poll_interval_secs,
            scale_up_cooldown_secs,
            scale_down_idle_secs,
            max_burst_vms,
        }
    }
}
