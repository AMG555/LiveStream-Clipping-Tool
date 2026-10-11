//! Thumbnail extraction job handler.

use anyhow::{Context, Result};
use std::path::PathBuf;
use tokio::process::Command;
use tracing::{info, instrument};

use crate::{
    config::Config,
    jobs::types::ThumbnailPayload,
    storage::r2::R2Client,
};

/// Extract a thumbnail frame and upload to R2.
#[instrument(skip(payload, r2, cfg), fields(
    clip_id = %payload.clip_id,
    offset  = payload.offset_secs,
    width   = payload.width,
))]
pub async fn run_thumbnail(
    payload: ThumbnailPayload,
    r2:      &R2Client,
    cfg:     &Config,
) -> Result<()> {
    let work_dir  = PathBuf::from(&cfg.work_dir);
    let job_dir   = work_dir.join(format!("thumb-{}", payload.clip_id));
    tokio::fs::create_dir_all(&job_dir).await?;

    let output_file = job_dir.join("thumbnail.jpg");

    // Convert quality 1–100 to ffmpeg q:v scale 1–31 (inverted: lower = better)
    let q_scale = ((100.0 - payload.quality as f64) / 100.0 * 30.0 + 1.0) as u32;
    let q_scale = q_scale.clamp(1, 31);

    let status = Command::new(&cfg.ffmpeg_path)
        .args([
            "-ss",      &format!("{:.3}", payload.offset_secs),
            "-i",       &payload.source_path,
            "-vframes", "1",
            "-vf",      &format!("scale={}:-2", payload.width),
            "-q:v",     &q_scale.to_string(),
            "-y",
            output_file.to_str().unwrap(),
        ])
        .status()
        .await
        .context("failed to spawn ffmpeg for thumbnail")?;

    if !status.success() {
        anyhow::bail!(
            "ffmpeg thumbnail failed with exit code: {}",
            status.code().unwrap_or(-1)
        );
    }

    r2.upload_file(&payload.output_key, &output_file, "image/jpeg")
        .await
        .context("thumbnail: R2 upload failed")?;

    tokio::fs::remove_dir_all(&job_dir).await.ok();

    info!(
        clip_id = %payload.clip_id,
        r2_key  = %payload.output_key,
        "thumbnail: job complete"
    );

    Ok(())
}
