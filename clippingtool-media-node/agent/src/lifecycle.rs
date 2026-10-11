//! Node lifecycle: registration, state changes, shutdown signal.

use anyhow::{Context, Result};
use serde::Serialize;
use tokio::signal;
use tracing::{info, warn};

use crate::config::Config;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeState {
    Provisioning,
    Active,
    Draining,
    Maintenance,
    Offline,
}

/// Register this node with the control plane.
///
/// Sends node identity, region, capacity, and connection details.
/// Uses exponential backoff — retries up to 10 times before giving up.
pub async fn register(cfg: &Config) -> Result<String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;

    let url = format!(
        "{}/v1/media-nodes-internal/register",
        cfg.control_plane_url.trim_end_matches('/')
    );

    let payload = serde_json::json!({
        "name":             cfg.node_name,
        "region":           cfg.node_region,
        "capacity_streams": cfg.capacity_streams,
        "provider":         cfg.provider,
        "api_base_url":     cfg.mediamtx_api_url,
        "rtmp_port":        cfg.rtmp_port,
        "hls_port":         cfg.hls_port,
    });

    let mut delay_secs = 1u64;
    let max_attempts   = 10;

    for attempt in 1..=max_attempts {
        match client.post(&url)
            .bearer_auth(&cfg.node_api_token)
            .json(&payload)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                let data: serde_json::Value = resp.json().await.unwrap_or_default();
                let registered_id = data["id"].as_str().unwrap_or(&cfg.node_id).to_string();
                info!(
                    node_id   = %registered_id,
                    node_name = %cfg.node_name,
                    region    = %cfg.node_region,
                    "node registered with control plane"
                );
                return Ok(registered_id);
            }
            Ok(resp) => {
                let status = resp.status();
                let body   = resp.text().await.unwrap_or_default();
                warn!(
                    attempt = attempt,
                    status  = %status,
                    body    = %body,
                    "registration rejected — retrying in {}s", delay_secs
                );
            }
            Err(e) => {
                warn!(
                    attempt = attempt,
                    error   = %e,
                    "registration request failed — retrying in {}s", delay_secs
                );
            }
        }

        if attempt < max_attempts {
            tokio::time::sleep(tokio::time::Duration::from_secs(delay_secs)).await;
            delay_secs = (delay_secs * 2).min(60); // exponential backoff, cap at 60s
        }
    }

    anyhow::bail!("failed to register with control plane after {} attempts", max_attempts)
}

/// Update node state in the control plane.
pub async fn set_state(cfg: &Config, state: NodeState) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;

    let url = format!(
        "{}/v1/media-nodes-internal/{}/heartbeat",
        cfg.control_plane_url.trim_end_matches('/'),
        cfg.node_id,
    );

    let payload = serde_json::json!({
        "active_streams":  0,
        "cpu_percent":     0.0,
        "memory_percent":  0.0,
        "disk_used_bytes": 0,
        "network_in_bps":  0,
        "network_out_bps": 0,
        "state":           state,
    });

    client.post(&url)
        .bearer_auth(&cfg.node_api_token)
        .json(&payload)
        .send()
        .await
        .context("set_state: request failed")?;

    Ok(())
}

/// Wait for SIGTERM or SIGINT.
pub async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let sigterm = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install SIGTERM handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let sigterm = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c  => info!("shutdown: SIGINT received"),
        _ = sigterm => info!("shutdown: SIGTERM received"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_node_state_serialization() {
        assert_eq!(serde_json::to_string(&NodeState::Active).unwrap(), "\"active\"");
        assert_eq!(serde_json::to_string(&NodeState::Provisioning).unwrap(), "\"provisioning\"");
        assert_eq!(serde_json::to_string(&NodeState::Draining).unwrap(), "\"draining\"");
        assert_eq!(serde_json::to_string(&NodeState::Maintenance).unwrap(), "\"maintenance\"");
        assert_eq!(serde_json::to_string(&NodeState::Offline).unwrap(), "\"offline\"");
    }
}
