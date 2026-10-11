//! Agent configuration.

use anyhow::{Context, Result};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Config {
    // ── Node identity ─────────────────────────────────────────────────────────
    /// Unique node identifier. Persisted across restarts.
    /// Set to a stable value (e.g. hostname-based UUID) in production.
    pub node_id:         String,
    pub node_name:       String,
    pub node_region:     String,
    pub capacity_streams: i32,
    pub provider:        String, // "mediamtx" | "antmedia"

    // ── Control plane ─────────────────────────────────────────────────────────
    pub control_plane_url: String,
    /// Bearer token for authenticating with the control plane API.
    pub node_api_token:    String,

    // ── MediaMTX API ──────────────────────────────────────────────────────────
    pub mediamtx_api_url:   String,  // e.g. http://127.0.0.1:9997
    pub mediamtx_api_token: Option<String>,

    // ── Ports ─────────────────────────────────────────────────────────────────
    pub rtmp_port: u16,
    pub hls_port:  u16,
    /// SRT ingest port. Default: 8890.
    /// Reported to the control plane in every heartbeat so the DB stays in sync.
    pub srt_port:  u16,

    // ── Recording / segment reporting ────────────────────────────────────────
    /// Optional: path to the NVMe recording directory.
    /// When set, the agent scans for new .ts segment files and reports them
    /// to the control plane. Example: `/mnt/nvme/recordings`
    /// Leave unset if this node doesn't record (e.g. relay-only nodes).
    pub recording_path: Option<String>,

    // ── Agent settings ────────────────────────────────────────────────────────
    pub heartbeat_interval_secs: u64,
    pub metrics_port:            u16,
    pub read_port:               u16,
    pub default_tenant_id:       String,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        dotenvy::dotenv().ok();

        let node_id = std::env::var("NODE_ID")
            .unwrap_or_else(|_| Uuid::new_v4().to_string());

        Ok(Self {
            node_id,
            node_name: std::env::var("NODE_NAME")
                .or_else(|_| hostname::get().map(|h| h.to_string_lossy().to_string()))
                .context("NODE_NAME is required (or hostname must be available)")?,
            node_region: std::env::var("NODE_REGION")
                .unwrap_or_else(|_| "default".into()),
            capacity_streams: std::env::var("CAPACITY_STREAMS")
                .unwrap_or_else(|_| "20".into())
                .parse()
                .context("CAPACITY_STREAMS must be a positive integer")?,
            provider: std::env::var("PROVIDER")
                .unwrap_or_else(|_| "mediamtx".into()),

            control_plane_url: std::env::var("CONTROL_PLANE_URL")
                .context("CONTROL_PLANE_URL is required")?,
            node_api_token: std::env::var("NODE_API_TOKEN")
                .context("NODE_API_TOKEN is required")?,

            mediamtx_api_url: std::env::var("MEDIAMTX_API_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:9997".into()),
            mediamtx_api_token: std::env::var("MEDIAMTX_API_TOKEN").ok(),

            rtmp_port: std::env::var("RTMP_PORT")
                .unwrap_or_else(|_| "1935".into())
                .parse()
                .context("RTMP_PORT must be a valid port number")?,
            hls_port: std::env::var("HLS_PORT")
                .unwrap_or_else(|_| "8888".into())
                .parse()
                .context("HLS_PORT must be a valid port number")?,
            srt_port: std::env::var("SRT_PORT")
                .unwrap_or_else(|_| "8890".into())
                .parse()
                .context("SRT_PORT must be a valid port number")?,

            recording_path: std::env::var("RECORDING_PATH").ok(),

            heartbeat_interval_secs: std::env::var("HEARTBEAT_INTERVAL_SECS")
                .unwrap_or_else(|_| "15".into())
                .parse()
                .context("HEARTBEAT_INTERVAL_SECS must be a positive integer")?,
            metrics_port: std::env::var("METRICS_PORT")
                .unwrap_or_else(|_| "9998".into())
                .parse()
                .context("METRICS_PORT must be a valid port number")?,
            read_port: std::env::var("READ_PORT")
                .unwrap_or_else(|_| "9995".into())
                .parse()
                .context("READ_PORT must be a valid port number")?,
            default_tenant_id: std::env::var("DEFAULT_TENANT_ID")
                .unwrap_or_else(|_| "org_default".into()),
        })
    }
}
