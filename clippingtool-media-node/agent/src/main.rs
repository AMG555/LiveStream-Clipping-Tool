//! ClippingTool media node monitoring agent.
//!
//! This binary runs alongside MediaMTX on every media node. Responsibilities:
//!
//! 1. **Registration**: registers this node with the Rust control plane on startup
//! 2. **Heartbeat**: POSTs health metrics to the control plane every 30 seconds
//! 3. **Prometheus metrics**: exposes a `/metrics` endpoint for Prometheus scraping
//! 4. **Graceful shutdown**: handles SIGTERM cleanly (sets node state to DRAINING)
//!
//! This is a compiled Rust binary — not a shell script. It provides:
//! - Structured JSON logging (tracing)
//! - Retry with exponential backoff on control plane unreachable
//! - TLS verification for all outbound HTTPS requests
//! - Prometheus metrics endpoint for monitoring stack integration

use tracing::info;

mod config;
mod heartbeat;
mod lifecycle;
mod mediamtx;
mod metrics_server;
mod segment_reporter;
mod system;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let cfg = config::Config::from_env()?;

    info!(
        node_id = %cfg.node_id,
        region = %cfg.node_region,
        "clippingtool-media-agent starting"
    );

    // Register with control plane (retries with backoff)
    let registered_id = lifecycle::register(&cfg).await?;
    let mut cfg = cfg;
    cfg.node_id = registered_id;

    // Spawn Prometheus metrics server on :9998 (internal only)
    let _metrics_server = tokio::spawn(metrics_server::serve(cfg.metrics_port));

    // Spawn heartbeat task
    let heartbeat_handle = {
        let cfg = cfg.clone();
        tokio::spawn(heartbeat::run(cfg))
    };

    // Spawn segment reporter task (only if RECORDING_PATH is set)
    let segment_handle = if cfg.recording_path.is_some() {
        let cfg = cfg.clone();
        info!("segment_reporter: RECORDING_PATH set — starting segment reporter");
        Some(tokio::spawn(segment_reporter::run(cfg)))
    } else {
        info!("segment_reporter: RECORDING_PATH not set — skipping");
        None
    };

    // Wait for SIGTERM or SIGINT
    lifecycle::shutdown_signal().await;

    info!("shutdown signal received — setting node state to DRAINING");
    lifecycle::set_state(&cfg, lifecycle::NodeState::Draining).await.ok();

    heartbeat_handle.abort();
    if let Some(h) = segment_handle { h.abort(); }
    info!("agent shutdown complete");

    Ok(())
}
