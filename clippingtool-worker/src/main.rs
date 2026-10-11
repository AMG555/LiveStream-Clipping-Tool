//! ClippingTool worker — entry point.
//!
//! Starts the worker process:
//! 1. Loads configuration from environment
//! 2. Registers with the control plane API
//! 3. Spawns queue consumer tasks (one per queue)
//! 4. Handles SIGTERM gracefully (drains in-flight jobs before exit)

use tracing::info;

mod config;
mod ffmpeg;
mod jobs;
mod lifecycle;
mod queues;
mod storage;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Initialize structured JSON logging
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    // Load configuration
    let cfg = config::Config::from_env()?;

    info!(
        version     = env!("CARGO_PKG_VERSION"),
        worker_id   = %cfg.worker_id,
        region      = %cfg.worker_region,
        pool_type   = cfg.worker_pool_type.as_str(),
        "starting clippingtool-worker"
    );

    // Set up graceful shutdown signal
    let shutdown = lifecycle::shutdown_signal();

    // Register this worker with the control plane
    // Passes pool type + max_concurrency so the control plane knows this worker's capabilities
    let ctrl = lifecycle::ControlPlaneClient::new(&cfg);
    ctrl.register(&cfg).await?;

    // Spawn heartbeat task
    let heartbeat_handle = {
        let ctrl = ctrl.clone();
        tokio::spawn(async move { ctrl.run_heartbeat().await })
    };

    // Build Redis connection
    let redis = redis::Client::open(cfg.redis_url.as_str())?;

    // Build R2 storage client
    let r2 = storage::r2::R2Client::new(&cfg).await;

    // Spawn queue consumer tasks — pass the shared active_jobs counter so the
    // heartbeat loop can report real utilization to the control plane.
    let active_jobs_counter = ctrl.active_jobs_counter();
    let consumer_handles = queues::spawn_consumers(cfg.clone(), redis, r2, active_jobs_counter).await?;

    // Wait for shutdown signal
    shutdown.await;
    info!("shutdown signal received — draining in-flight jobs");

    // Signal all consumers to stop accepting new jobs
    lifecycle::drain_consumers(&consumer_handles).await;

    // Update state to DRAINING in control plane
    ctrl.set_state(lifecycle::WorkerState::Offline).await.ok();

    // Abort heartbeat
    heartbeat_handle.abort();

    info!("worker shutdown complete");
    Ok(())
}
