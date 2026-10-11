//! Publishing executor: deliver a ready clip to an RTMP destination via FFmpeg.
//!
//! This is the final step in the publishing pipeline:
//!
//! ```
//! API creates publishing_job (status=queued)
//!   → worker BLPOP from ct:queue:publishing
//!   → fetch clip R2 URL + destination credentials (via control plane API)
//!   → ffmpeg -re -i <clip_url> -c copy -f flv <rtmp_url>/<stream_key>
//!   → PATCH /v1/publishing/:id { status: completed | failed }
//! ```
//!
//! ## Security
//! Destination credentials (RTMP URL + stream key) are NEVER in the job payload.
//! The worker fetches them at execution time from the control plane API using
//! an internal `WORKER_API_TOKEN`. The API decrypts them from AES-256-GCM storage
//! and returns them once over TLS. They are held in memory only for the duration
//! of the FFmpeg process and are not logged.
//!
//! ## Retry behaviour
//! RTMP failures (connection refused, auth error) are retried up to `max_retries`
//! times with exponential backoff. Network timeouts and FFmpeg errors are treated
//! the same. The job is dead-lettered after exhausting retries.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::process::Command;
use tracing::{error, info, instrument, warn};
use uuid::Uuid;

use crate::config::Config;

// ── Job payload ───────────────────────────────────────────────────────────────

/// Publishing job payload — enqueued by the Rust API when a user submits
/// `POST /v1/publishing`. Credentials are intentionally absent; they are
/// fetched at execution time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishingPayload {
    /// The publishing_jobs row ID — used for status callbacks.
    pub publishing_job_id: Uuid,
    /// The owning organization.
    pub organization_id:   Uuid,
    /// The clip to publish (must be status=ready with output_key set).
    pub clip_id:           Uuid,
    /// The destination to publish to.
    pub destination_id:    Uuid,
}

// ── Internal API response types ───────────────────────────────────────────────

/// Returned by GET /v1/internal/publishing/:id/exec-context
/// Contains everything the worker needs to execute the job.
///
/// This endpoint is internal-only (requires WORKER_API_TOKEN bearer auth).
/// Credentials are decrypted by the API before being returned over TLS.
#[derive(Debug, Deserialize)]
struct ExecContext {
    /// Pre-signed R2 URL for the clip MP4 (15-minute TTL).
    clip_url:         String,
    /// RTMP ingest URL for the destination. e.g. rtmp://a.rtmp.youtube.com/live2
    rtmp_url:         String,
    /// Stream key for the destination. Appended to rtmp_url.
    stream_key:       String,
    /// Maximum publish duration in seconds (0 = no limit).
    #[serde(default)]
    max_duration_secs: u64,
}

// ── Main executor ─────────────────────────────────────────────────────────────

#[instrument(skip(payload, cfg), fields(
    job_id  = %payload.publishing_job_id,
    clip_id = %payload.clip_id,
    dst_id  = %payload.destination_id,
))]
pub async fn run_publishing(
    payload: PublishingPayload,
    cfg:     &Config,
) -> Result<()> {
    info!("publishing: fetching exec context");

    // Step 1: Fetch execution context from control plane.
    let ctx = fetch_exec_context(&payload, cfg).await
        .context("publishing: failed to fetch exec context")?;

    // Step 2: Mark job as running (non-fatal — proceed even if this 404s).
    patch_status(&payload.publishing_job_id, "running", None, cfg).await.ok();

    // Step 3: Invoke FFmpeg.
    let result = run_ffmpeg_publish(&ctx, cfg).await;

    // Step 4: Report final status back to control plane.
    match &result {
        Ok(_) => {
            info!("publishing: ffmpeg completed successfully");
            patch_status(&payload.publishing_job_id, "completed", None, cfg).await
              .context("publishing: failed to mark completed")?;
        }
        Err(e) => {
            let msg = format!("{e:#}");
            error!(error = %msg, "publishing: ffmpeg failed");
            patch_status(&payload.publishing_job_id, "failed", Some(msg), cfg).await
              .context("publishing: failed to mark failed")?;
        }
    }

    result
}

// ── Fetch exec context ────────────────────────────────────────────────────────

async fn fetch_exec_context(
    payload: &PublishingPayload,
    cfg:     &Config,
) -> Result<ExecContext> {
    let url = format!(
        "{}/v1/internal/publishing/{}/exec-context",
        cfg.control_plane_url.trim_end_matches('/'),
        payload.publishing_job_id,
    );

    let client = build_http_client()?;
    let resp = client
        .get(&url)
        .bearer_auth(&cfg.worker_api_token)
        .send()
        .await
        .context("exec-context: HTTP request failed")?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body   = resp.text().await.unwrap_or_default();
        anyhow::bail!("exec-context: HTTP {} — {}", status, body);
    }

    resp.json::<ExecContext>()
        .await
        .context("exec-context: failed to parse response")
}

// ── FFmpeg RTMP push ──────────────────────────────────────────────────────────

async fn run_ffmpeg_publish(ctx: &ExecContext, cfg: &Config) -> Result<()> {
    // Build the full RTMP output URL: <rtmp_url>/<stream_key>
    // Some platforms embed the key in the URL directly; others append it.
    // We always construct: rtmp_url/stream_key (trailing slash normalised).
    let rtmp_output = format!(
        "{}/{}",
        ctx.rtmp_url.trim_end_matches('/'),
        ctx.stream_key,
    );

    let mut args: Vec<String> = vec![
        // Suppress banner
        "-hide_banner".into(),
        "-loglevel".into(), "error".into(),
        // Re-mux at realtime speed (required for live RTMP push)
        "-re".into(),
        // Input: presigned R2 URL or local path
        "-i".into(), ctx.clip_url.clone(),
        // Select all video and audio streams explicitly.
        // Without -map, FFmpeg's default stream selection may silently drop
        // the audio track if the input has multiple streams or a subtitle track.
        // The ? suffix makes each stream optional (no error if absent).
        "-map".into(), "0:v?".into(),
        "-map".into(), "0:a?".into(),
        // Stream copy — no re-encode (the clip is already a finished MP4)
        "-c".into(), "copy".into(),
        // RTMP output
        "-f".into(), "flv".into(),
    ];

    // Optional max duration (e.g. for scheduled publishing windows)
    if ctx.max_duration_secs > 0 {
        args.push("-t".into());
        args.push(ctx.max_duration_secs.to_string());
    }

    // Network timeout: 30s connect + 30s read for RTMP
    args.push("-rw_timeout".into());
    args.push("30000000".into()); // microseconds

    // The output RTMP URL — added last
    args.push(rtmp_output.clone());

    // Redact stream key in log output
    let log_url = format!(
        "{}/{}",
        ctx.rtmp_url.trim_end_matches('/'),
        "*".repeat(8),
    );
    info!(output_url = %log_url, "publishing: starting ffmpeg RTMP push");

    let mut cmd = Command::new(&cfg.ffmpeg_path);
    cmd.args(&args)
       .kill_on_drop(true);

    let output = cmd.output().await
        .context("publishing: failed to spawn ffmpeg")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("ffmpeg exited with {}: {}", output.status, stderr.trim());
    }

    info!("publishing: ffmpeg RTMP push complete");
    Ok(())
}

// ── Status callback ───────────────────────────────────────────────────────────

async fn patch_status(
    job_id:        &Uuid,
    status:        &str,
    error_message: Option<String>,
    cfg:           &Config,
) -> Result<()> {
    let url = format!(
        "{}/v1/internal/publishing/{}",
        cfg.control_plane_url.trim_end_matches('/'),
        job_id,
    );

    let body = serde_json::json!({
        "status":        status,
        "error_message": error_message,
    });

    let client = build_http_client()?;
    let resp = client
        .patch(&url)
        .bearer_auth(&cfg.worker_api_token)
        .json(&body)
        .send()
        .await
        .context("status callback: HTTP request failed")?;

    if !resp.status().is_success() {
        let s = resp.status();
        let b = resp.text().await.unwrap_or_default();
        warn!(status = %s, body = %b, "publishing: status callback non-success (non-fatal)");
    }

    Ok(())
}

// ── HTTP client ───────────────────────────────────────────────────────────────

fn build_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("clippingtool-worker/1.0")
        .build()
        .context("failed to build HTTP client")
}
