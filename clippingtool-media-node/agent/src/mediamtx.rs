#![allow(dead_code)]

//! MediaMTX API client — queries the local MediaMTX instance on this node.

use anyhow::Result;
use serde::Deserialize;

use crate::config::Config;

#[derive(Debug, Deserialize)]
struct PathListResponse {
    items: Vec<PathItem>,
}

#[derive(Debug, Deserialize)]
struct PathItem {
    name:  String,
    ready: bool,
}

/// Count how many paths on this MediaMTX node have an active publisher.
pub async fn count_active_paths(cfg: &Config) -> Result<i32> {
    let url = format!(
        "{}/v3/paths/list",
        cfg.mediamtx_api_url.trim_end_matches('/')
    );

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()?;

    let mut req = client.get(&url);
    if let Some(ref token) = cfg.mediamtx_api_token {
        req = req.bearer_auth(token);
    }

    let resp = req.send().await?;

    if !resp.status().is_success() {
        anyhow::bail!("MediaMTX API returned HTTP {}", resp.status());
    }

    let list: PathListResponse = resp.json().await?;
    let active = list.items.iter().filter(|p| p.ready).count() as i32;

    Ok(active)
}

/// List all active (ready) path names on this node.
pub async fn list_active_paths(cfg: &Config) -> Result<Vec<String>> {
    let url = format!(
        "{}/v3/paths/list",
        cfg.mediamtx_api_url.trim_end_matches('/')
    );

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()?;

    let mut req = client.get(&url);
    if let Some(ref token) = cfg.mediamtx_api_token {
        req = req.bearer_auth(token);
    }

    let resp = req.send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("MediaMTX paths/list returned HTTP {}", resp.status());
    }

    let list: PathListResponse = resp.json().await?;
    let paths: Vec<String> = list.items
        .into_iter()
        .filter(|p| p.ready)
        .map(|p| p.name)
        .collect();

    Ok(paths)
}
