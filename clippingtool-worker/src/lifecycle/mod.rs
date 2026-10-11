//! Worker lifecycle management.
//!
//! Handles:
//! - Worker registration with the control plane API
//! - Periodic heartbeat
//! - Graceful shutdown on SIGTERM / SIGINT
//! - Draining in-flight jobs before exit

use anyhow::{Context, Result};
use reqwest::Client;
use serde::Serialize;
use tokio::signal;
use tracing::{info, warn};

use crate::{config::Config, queues::ConsumerHandle};

// Maximum time (seconds) to wait for in-flight jobs to complete after SIGTERM.
// After this deadline, the process exits regardless — jobs will be re-queued
// from the dead-letter queue on the next worker startup.
const DRAIN_TIMEOUT_SECS: u64 = 120;

// ── Worker states ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerState {
    Ready,
    #[allow(dead_code)]
    Busy,
    #[allow(dead_code)]
    Draining,
    Offline,
}

// ── Control plane client ──────────────────────────────────────────────────────

/// HTTP client for communicating with the Rust control plane API.
#[derive(Clone)]
pub struct ControlPlaneClient {
    http:       Client,
    base_url:   String,
    token:      String,
    worker_id:  String,
    region:     String,
    /// Shared counter of currently in-flight jobs. Set by consumers; read by heartbeat.
    active_jobs: std::sync::Arc<std::sync::atomic::AtomicI32>,
}

impl ControlPlaneClient {
    pub fn new(cfg: &Config) -> Self {
        let http = Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .user_agent("clippingtool-worker/1.0")
            .build()
            .expect("reqwest client build failed");

        Self {
            http,
            base_url:    cfg.control_plane_url.clone(),
            token:       cfg.worker_api_token.clone(),
            worker_id:   cfg.worker_id.clone(),
            region:      cfg.worker_region.clone(),
            active_jobs: std::sync::Arc::new(std::sync::atomic::AtomicI32::new(0)),
        }
    }

    /// Returns a clone of the shared active-jobs counter.
    /// Pass this to `spawn_consumers` so consumers can update it.
    pub fn active_jobs_counter(&self) -> std::sync::Arc<std::sync::atomic::AtomicI32> {
        std::sync::Arc::clone(&self.active_jobs)
    }

    /// Register this worker with the control plane.
    /// Idempotent — safe to call on every restart.
    pub async fn register(&self, cfg: &Config) -> Result<()> {
        let max_concurrency = cfg.worker_pool_type.default_concurrency() as i32;
        // Allow override via MAX_CONCURRENCY env var (already parsed in config if present)
        let payload = serde_json::json!({
            "worker_id":       self.worker_id,
            "worker_pool":     cfg.worker_pool_type.as_str(),
            "region":          self.region,
            "state":           "ready",
            "max_concurrency": max_concurrency,
        });

        let resp = self.http
            .post(format!("{}/v1/workers/register", self.base_url))
            .bearer_auth(&self.token)
            .json(&payload)
            .send()
            .await
            .context("worker register: request failed")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body   = resp.text().await.unwrap_or_default();
            // Log warning but don't fail startup — control plane may not have the
            // /workers endpoint yet; it's additive.
            warn!(
                status = %status,
                body   = %body,
                "worker register: control plane returned non-2xx (continuing)"
            );
        } else {
            info!(worker_id = %self.worker_id, "worker registered with control plane");
        }

        Ok(())
    }

    /// Run a periodic heartbeat loop.
    /// Sends state + queue depths to the control plane every 15 seconds.
    pub async fn run_heartbeat(&self) {
        let mut interval = tokio::time::interval(
            tokio::time::Duration::from_secs(15)
        );
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            interval.tick().await;
            if let Err(e) = self.send_heartbeat(WorkerState::Ready).await {
                warn!(error = %e, "worker heartbeat failed");
            }
        }
    }

    /// Send a single heartbeat to the control plane.
    /// Reports the current `active_jobs` count from the shared atomic counter.
    pub async fn send_heartbeat(&self, state: WorkerState) -> Result<()> {
        let current_active = self.active_jobs.load(std::sync::atomic::Ordering::Relaxed);
        let payload = serde_json::json!({
            "worker_id":   self.worker_id,
            "state":       state,
            "active_jobs": current_active,
        });

        let resp = self.http
            .post(format!("{}/v1/workers/{}/heartbeat", self.base_url, self.worker_id))
            .bearer_auth(&self.token)
            .json(&payload)
            .send()
            .await
            .context("heartbeat: request failed")?;

        if !resp.status().is_success() {
            let status = resp.status();
            warn!(status = %status, "worker heartbeat: non-2xx response");
        }

        Ok(())
    }

    /// Update this worker's state in the control plane.
    pub async fn set_state(&self, state: WorkerState) -> Result<()> {
        self.send_heartbeat(state).await
    }
}

// ── Graceful shutdown ─────────────────────────────────────────────────────────

/// Returns a future that completes when SIGTERM or SIGINT is received.
pub async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c   => info!("shutdown: received SIGINT (Ctrl+C)"),
        _ = terminate => info!("shutdown: received SIGTERM"),
    }
}

/// Signal all consumers to drain (stop accepting new jobs), then wait for
/// in-flight jobs to finish — up to `DRAIN_TIMEOUT_SECS`.
///
/// # How this works
///
/// Each `ConsumerHandle` has a `shutdown` atomic flag. When set, the consumer's
/// loop checks the flag before the next BLPOP and exits once all semaphore permits
/// are returned (i.e. all in-flight jobs finish). We poll here rather than joining
/// the spawned tasks because Tokio `spawn` returns a `JoinHandle` we don't hold.
///
/// Polling interval is 250ms — fine-grained enough without busy-spinning.
pub async fn drain_consumers(handles: &[ConsumerHandle]) {
    info!(count = handles.len(), "draining consumers: signaling shutdown");

    // 1. Signal every consumer to stop accepting new jobs.
    for handle in handles {
        handle.signal_shutdown();
        info!(queue = %handle.queue_name, "consumer drain signaled");
    }

    // 2. Poll until all consumers have confirmed shutdown, or the timeout expires.
    //    Each consumer sets `shutdown_confirmed` when its semaphore drains.
    let deadline = tokio::time::Instant::now()
        + tokio::time::Duration::from_secs(DRAIN_TIMEOUT_SECS);

    let poll_interval = tokio::time::Duration::from_millis(250);

    loop {
        // All consumers have confirmed they are done
        let all_done = handles.iter().all(|h| h.is_shutdown_confirmed());

        if all_done {
            info!("drain complete: all consumers idle — exiting cleanly");
            return;
        }

        if tokio::time::Instant::now() >= deadline {
            let remaining: Vec<_> = handles
                .iter()
                .filter(|h| !h.is_shutdown_confirmed())
                .map(|h| h.queue_name.as_str())
                .collect();
            warn!(
                queues = ?remaining,
                timeout_secs = DRAIN_TIMEOUT_SECS,
                "drain timeout reached — exiting with in-flight jobs (will be re-queued via dead-letter)"
            );
            return;
        }

        tokio::time::sleep(poll_interval).await;
    }
}
