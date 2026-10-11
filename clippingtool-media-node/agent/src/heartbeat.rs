//! Heartbeat: collects system + MediaMTX metrics and POSTs to control plane.

use anyhow::Result;
use reqwest::Client;
use tracing::{error, info, warn};

use crate::{config::Config, mediamtx, system};

/// Run the heartbeat loop. Runs indefinitely until the task is aborted.
pub async fn run(cfg: Config) {
    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .user_agent("clippingtool-media-agent/1.0")
        .build()
        .expect("reqwest client build failed");

    let mut interval = tokio::time::interval(
        tokio::time::Duration::from_secs(cfg.heartbeat_interval_secs)
    );
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    info!(
        node_id  = %cfg.node_id,
        interval = cfg.heartbeat_interval_secs,
        "heartbeat: starting"
    );

    loop {
        interval.tick().await;

        if let Err(e) = send_heartbeat(&client, &cfg).await {
            error!(error = %e, "heartbeat: send failed");
        }
    }
}

async fn send_heartbeat(client: &Client, cfg: &Config) -> Result<()> {
    // ── Collect system metrics ────────────────────────────────────────────────
    let sys = system::collect().await;

    // ── Query MediaMTX for active stream count ────────────────────────────────
    let active_streams = mediamtx::count_active_paths(cfg).await.unwrap_or_else(|e| {
        warn!(error = %e, "heartbeat: failed to query MediaMTX — using 0");
        0
    });

    // ── POST to control plane ─────────────────────────────────────────────────
    let url = format!(
        "{}/v1/media-nodes-internal/{}/heartbeat",
        cfg.control_plane_url.trim_end_matches('/'),
        cfg.node_id,
    );

    let payload = serde_json::json!({
        "active_streams":   active_streams,
        "cpu_percent":      sys.cpu_percent,
        "memory_percent":   sys.memory_percent,
        "disk_used_bytes":  sys.disk_used_bytes,
        "network_in_bps":   sys.network_in_bps,
        "network_out_bps":  sys.network_out_bps,
        "state":            "active",
        "clock_drift_ms":   crate::clock::ClockMonitor::check_drift().drift_ms,
        // Self-report ports so the control plane DB stays accurate even if
        // the node was initially registered before migration 013 added srt_port.
        "rtmp_port":        cfg.rtmp_port,
        "hls_port":         cfg.hls_port,
        "srt_port":         cfg.srt_port,
    });

    let resp = client
        .post(&url)
        .bearer_auth(&cfg.node_api_token)
        .json(&payload)
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body   = resp.text().await.unwrap_or_default();
        anyhow::bail!("control plane returned HTTP {} — {}", status, body);
    }

    info!(
        node_id        = %cfg.node_id,
        active_streams = active_streams,
        cpu_pct        = sys.cpu_percent,
        mem_pct        = sys.memory_percent,
        "heartbeat: sent"
    );

    Ok(())
}
