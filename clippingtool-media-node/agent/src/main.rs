//! ClippingTool media node monitoring agent.
//!
//! Autonomous Media Node Agent (Revision 2 Architecture):
//! 1. Registration & Heartbeat: Reports node health and clock drift (<200ms) to control plane
//! 2. Autonomous Outbox & Direct R2 Shipping: Stores segment metadata in SQLite outbox,
//!    ships directly to R2 DVR bucket with 4 parallel uploads & 30% NIC limit.
//! 3. 60s Authoritative Directory Scanner: Reconciles NVMe disk against outbox.
//! 4. 5-Tier Disk Pressure Policy: 12h local retention; never drops unverified segments.
//! 5. Local Authenticated Segment Read Server: Serves recent (<12h) segments directly to workers.
//! 6. Local Credential Cache: Validates ingest tokens and SRT passphrases locally without API callback.

use std::path::PathBuf;
use std::time::Duration;
use tracing::{error, info};

pub mod clock;
pub mod config;
pub mod credentials;
pub mod disk_guard;
pub mod heartbeat;
pub mod lifecycle;
pub mod mediamtx;
pub mod metrics_server;
pub mod outbox;
pub mod r2_uploader;
pub mod read_server;
pub mod scanner;
pub mod segment_reporter;
pub mod system;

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

    // Autonomous Media Subsystems (when RECORDING_PATH is set)
    let mut autonomous_handles = Vec::new();

    if let Some(recording_path_str) = &cfg.recording_path {
        let rec_path = PathBuf::from(recording_path_str);
        let outbox_path = rec_path.join(".outbox.db");

        match outbox::OutboxDb::new(&outbox_path) {
            Ok(outbox_db) => {
                info!(path = ?outbox_path, "initialized durable sqlite outbox");

                // 1. Directory Scanner
                let scanner_cfg = scanner::ScannerConfig {
                    recording_dir: rec_path.clone(),
                    tenant_id: cfg.default_tenant_id.clone(),
                    scan_interval: Duration::from_secs(60),
                    segment_duration_ms: 4000,
                    settle_age_secs: 2,
                };
                let dir_scanner = scanner::DirectoryScanner::new(scanner_cfg, outbox_db.clone());
                autonomous_handles.push(tokio::spawn(dir_scanner.run_loop()));

                // 2. Direct R2 Uploader loop
                let r2_uploader = r2_uploader::R2Uploader::new(
                    r2_uploader::R2UploaderConfig {
                        default_tenant_id: cfg.default_tenant_id.clone(),
                        ..Default::default()
                    },
                    outbox_db.clone(),
                );
                let uploader_task = tokio::spawn(async move {
                    loop {
                        match r2_uploader.process_pending_batch(10).await {
                            Ok(0) => tokio::time::sleep(Duration::from_millis(500)).await,
                            Ok(n) => info!(count = n, "shipped segment batch to r2"),
                            Err(e) => {
                                error!(err = %e, "r2 uploader error; backoff 2s");
                                tokio::time::sleep(Duration::from_secs(2)).await;
                            }
                        }
                    }
                });
                autonomous_handles.push(uploader_task);

                // 3. 5-Tier Disk Guard
                let disk_guard = disk_guard::DiskGuard::new(
                    disk_guard::DiskGuardConfig {
                        recording_path: rec_path.clone(),
                        local_window_hours: 12,
                        check_interval: Duration::from_secs(60),
                    },
                    outbox_db.clone(),
                );
                autonomous_handles.push(tokio::spawn(disk_guard.run_loop()));

                // 4. Authenticated Local Segment Read Server (for worker fast-path)
                let read_state = read_server::ReadServerState {
                    recording_path: rec_path.clone(),
                    auth_token: cfg.node_api_token.clone(),
                };
                let read_app = read_server::make_router(read_state);
                let read_addr = std::net::SocketAddr::from(([0, 0, 0, 0], cfg.read_port));
                autonomous_handles.push(tokio::spawn(async move {
                    info!(addr = %read_addr, "starting local authenticated segment read server");
                    if let Ok(listener) = tokio::net::TcpListener::bind(read_addr).await {
                        let _ = axum::serve(listener, read_app).await;
                    }
                }));
            }
            Err(e) => {
                error!(err = %e, "failed opening sqlite outbox; falling back to legacy reporter");
                let cfg_legacy = cfg.clone();
                autonomous_handles.push(tokio::spawn(segment_reporter::run(cfg_legacy)));
            }
        }
    } else {
        info!("RECORDING_PATH not set — node operating in relay-only mode");
    }

    // Wait for SIGTERM or SIGINT
    lifecycle::shutdown_signal().await;

    info!("shutdown signal received — setting node state to DRAINING");
    lifecycle::set_state(&cfg, lifecycle::NodeState::Draining).await.ok();

    heartbeat_handle.abort();
    for h in autonomous_handles {
        h.abort();
    }
    info!("agent shutdown complete");

    Ok(())
}
