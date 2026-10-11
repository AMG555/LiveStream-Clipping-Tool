//! Control plane callback: report clip job completion or failure back to the API.
//!
//! Called after FFmpeg finishes and R2 upload succeeds (or fails).
//! The API updates `clips.status` and `processing_jobs.status` accordingly.
//!
//! Endpoints used:
//!   POST /v1/internal/clips/:clip_id/complete  — success
//!   POST /v1/internal/clips/:clip_id/failed    — failure
//!
//! Auth: Bearer WORKER_API_TOKEN

use anyhow::{Context, Result};
use std::time::Duration;
use tracing::{info, warn};
use uuid::Uuid;

use crate::config::Config;

/// Report that a clip job completed successfully.
///
/// `output_key`    — the R2 object key of the uploaded clip MP4.
/// `job_id`        — the `processing_jobs.id` row to mark completed.
/// `storage_bytes` — size of the uploaded object in bytes (used for billing/quota).
pub async fn report_complete(
    clip_id:       Uuid,
    job_id:        Uuid,
    output_key:    &str,
    storage_bytes: i64,
    cfg:           &Config,
) -> Result<()> {
    let url = format!(
        "{}/v1/internal/clips/{}/complete",
        cfg.control_plane_url.trim_end_matches('/'),
        clip_id,
    );

    let body = serde_json::json!({
        "output_key":    output_key,
        "job_id":        job_id,
        "storage_bytes": storage_bytes,
    });

    let client = build_client()?;
    let resp = client
        .post(&url)
        .bearer_auth(&cfg.worker_api_token)
        .json(&body)
        .send()
        .await
        .context("clip callback complete: HTTP request failed")?;

    if resp.status().is_success() {
        info!(clip_id = %clip_id, job_id = %job_id, "clip callback: reported complete");
    } else {
        let status = resp.status();
        let text   = resp.text().await.unwrap_or_default();
        warn!(clip_id = %clip_id, %status, body = %text, "clip callback: complete non-success (non-fatal)");
    }

    Ok(())
}

/// Report that a clip job failed.
///
/// `error_message` — human-readable error from FFmpeg or R2 upload.
/// `job_id`        — the `processing_jobs.id` row to mark failed.
#[allow(dead_code)]
pub async fn report_failed(
    clip_id:       Uuid,
    job_id:        Uuid,
    error_message: &str,
    cfg:           &Config,
) -> Result<()> {
    let url = format!(
        "{}/v1/internal/clips/{}/failed",
        cfg.control_plane_url.trim_end_matches('/'),
        clip_id,
    );

    let body = serde_json::json!({
        "error_message": error_message,
        "job_id":        job_id,
    });

    let client = build_client()?;
    let resp = client
        .post(&url)
        .bearer_auth(&cfg.worker_api_token)
        .json(&body)
        .send()
        .await
        .context("clip callback failed: HTTP request failed")?;

    if resp.status().is_success() {
        info!(clip_id = %clip_id, job_id = %job_id, "clip callback: reported failed");
    } else {
        let status = resp.status();
        let text   = resp.text().await.unwrap_or_default();
        warn!(clip_id = %clip_id, %status, body = %text, "clip callback: failed non-success (non-fatal)");
    }

    Ok(())
}

fn build_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("clippingtool-worker/1.0")
        .build()
        .context("failed to build HTTP client for clip callback")
}
