//! Clip copy job handler: stream copy without re-encoding.
//!
//! # Strategy
//! Use FFmpeg concat demuxer + `-c copy` for near-zero CPU cost.
//!
//! Pipeline:
//! 1. Build a concat list file pointing at the required segments (NVMe paths or R2 URLs).
//! 2. Run: `ffmpeg -f concat -safe 0 -i concat_list.txt -ss <start> -t <dur>
//!           -c copy -movflags +faststart -y output.mp4`
//! 3. Upload output.mp4 to R2 at `output_key`.
//! 4. Clean up temp files.
//!
//! # Why stream copy matters
//! Re-encoding 1080p60 is 10–50× more expensive than stream copy.
//! We always attempt copy first; transcode only when the user explicitly
//! requests crop/resize/overlay (ClipTranscodePayload).
//!
//! # Segment sources: NVMe paths vs R2 presigned URLs
//!
//! Segments resolved from the DVR index may be:
//! - **NVMe-local** (status='available'): absolute paths like `/mnt/nvme/recordings/...`
//! - **R2-archived** (status='archived'): presigned HTTPS URLs
//!
//! FFmpeg supports both as input sources, but the `ffconcat` format differs:
//!
//! ```text
//! # Local path — single-quoted
//! file '/mnt/nvme/recordings/stream-abc/11-15-00.ts'
//!
//! # HTTPS URL — bare (no quotes; ffconcat does not escape URLs)
//! file https://r2.cloudflarestorage.com/bucket/org/.../seg.ts?X-Amz-Signature=...
//! ```
//!
//! This module detects URLs by the `http` prefix and formats them accordingly.
//! `has_archived_segments` in the payload is informational; FFmpeg handles the
//! actual download transparently. For archived segments, we add `-reconnect 1`
//! and `-reconnect_streamed 1` FFmpeg flags to handle transient network errors.

use anyhow::{Context, Result};
use std::path::PathBuf;
use tokio::process::Command;
use tracing::{info, instrument};
use uuid::Uuid;

use crate::{
    config::Config,
    ffmpeg::callback,
    jobs::types::ClipCopyPayload,
    storage::r2::R2Client,
};

/// Execute a clip copy job.
#[instrument(skip(payload, r2, cfg), fields(
    clip_id = %payload.clip_id,
    job_id  = %job_id,
    segments = payload.segment_paths.len(),
    duration = payload.duration_secs,
))]
pub async fn run_clip_copy(
    payload: ClipCopyPayload,
    job_id:  Uuid,
    r2:      &R2Client,
    cfg:     &Config,
) -> Result<()> {
    let work_dir  = PathBuf::from(&cfg.work_dir);
    let job_dir   = work_dir.join(payload.clip_id.to_string());
    tokio::fs::create_dir_all(&job_dir).await?;

    let concat_file  = job_dir.join("concat.txt");
    let output_file  = job_dir.join("output.mp4");
    let thumb_file   = job_dir.join("thumbnail.jpg");

    // ── 1. Build FFmpeg concat list ───────────────────────────────────────────
    let (concat_content, has_url_segments) = build_concat_content(&payload.segment_paths);

    tokio::fs::write(&concat_file, &concat_content)
        .await
        .context("failed to write concat list")?;

    info!(
        concat_file     = %concat_file.display(),
        url_segments    = has_url_segments,
        archived        = payload.has_archived_segments,
        "clip_copy: concat list written"
    );

    // ── 2. Build and run FFmpeg command ───────────────────────────────────────
    // Output-side `-ss` / `-t` (not input-side) to avoid issues at boundaries.
    // For URL segments, add reconnect flags to handle transient R2 errors.
    let mut cmd = Command::new(&cfg.ffmpeg_path);

    // For HTTP inputs in the concat list, enable reconnect behaviour.
    // These flags must come BEFORE the -i argument.
    if has_url_segments {
        cmd.args([
            "-reconnect",        "1",
            "-reconnect_streamed","1",
            "-reconnect_delay_max","5",
        ]);
    }

    cmd.args([
        "-f",    "concat",
        "-safe", "0",
        "-i",    concat_file.to_str().unwrap(),
    ]);

    // Output trim
    if payload.start_offset_secs > 0.0 {
        cmd.args(["-ss", &format!("{:.3}", payload.start_offset_secs)]);
    }
    cmd.args([
        "-t",                 &format!("{:.3}", payload.duration_secs),
        // Explicit stream maps: copy all video and all audio tracks present in
        // the source. The ? suffix makes each map optional — clips with no audio
        // track (video-only streams) succeed rather than erroring on -map 0:a?.
        "-map",               "0:v?",
        "-map",               "0:a?",
        "-c",                 "copy",
        "-movflags",          "+faststart",
        "-avoid_negative_ts", "1",
        "-y",                 // overwrite without prompting
        output_file.to_str().unwrap(),
    ]);

    let status = cmd.status()
        .await
        .context("failed to spawn ffmpeg for clip_copy")?;

    if !status.success() {
        anyhow::bail!(
            "ffmpeg clip_copy failed with exit code: {}",
            status.code().unwrap_or(-1)
        );
    }

    info!(output = %output_file.display(), "clip_copy: ffmpeg completed");

    // ── 3. Upload to R2 ───────────────────────────────────────────────────────
    // Read file size before upload (file still on disk at this point)
    let storage_bytes: i64 = tokio::fs::metadata(&output_file)
        .await
        .map(|m| m.len() as i64)
        .unwrap_or(0);

    r2.upload_file(
        &payload.output_key,
        &output_file,
        "video/mp4",
    )
    .await
    .context("clip_copy: R2 upload failed")?;

    info!(
        r2_key        = %payload.output_key,
        storage_bytes = storage_bytes,
        "clip_copy: uploaded to R2"
    );

    // ── 4. Optional thumbnail ─────────────────────────────────────────────────
    if payload.generate_thumbnail {
        // Extract frame at 1 second into the clip (or 0 if shorter)
        let thumb_offset = payload.duration_secs.min(1.0);
        generate_thumbnail_from_file(
            &cfg.ffmpeg_path,
            output_file.to_str().unwrap(),
            thumb_file.to_str().unwrap(),
            thumb_offset,
            1280,
            85,
        )
        .await?;

        let thumb_key = payload.output_key
            .replace(".mp4", "_thumb.jpg")
            .replace("clips/", "thumbnails/");

        r2.upload_file(&thumb_key, &thumb_file, "image/jpeg")
            .await
            .context("clip_copy: thumbnail R2 upload failed")?;

        let thumb_key_clips = payload.output_key.replace(".mp4", "_thumb.jpg");
        let _ = r2.upload_file(&thumb_key_clips, &thumb_file, "image/jpeg").await;

        info!(r2_key = %thumb_key, "clip_copy: thumbnail uploaded");
    }

    // ── 5. Cleanup ────────────────────────────────────────────────────────────
    tokio::fs::remove_dir_all(&job_dir).await.ok();

    // ── 6. Report success to control plane ───────────────────────────────────
    callback::report_complete(payload.clip_id, job_id, &payload.output_key, storage_bytes, cfg)
        .await
        .context("clip_copy: failed to report completion to control plane")?;

    info!(clip_id = %payload.clip_id, "clip_copy: job complete");
    Ok(())
}

/// Extract a single frame from a video file and save as JPEG.
pub async fn generate_thumbnail_from_file(
    ffmpeg_path: &str,
    input_path:  &str,
    output_path: &str,
    offset_secs: f64,
    width:       u32,
    quality:     u8,
) -> Result<()> {
    let q_scale = ((100.0 - quality as f64) / 100.0 * 31.0 + 1.0) as u32;
    let q_scale = q_scale.clamp(1, 31);

    let status = Command::new(ffmpeg_path)
        .args([
            "-ss",      &format!("{:.3}", offset_secs),
            "-i",       input_path,
            "-vframes", "1",
            "-vf",      &format!("scale={}:-2", width),
            "-q:v",     &q_scale.to_string(),
            "-y",
            output_path,
        ])
        .status()
        .await
        .context("failed to spawn ffmpeg for thumbnail")?;

    if !status.success() {
        anyhow::bail!(
            "ffmpeg thumbnail extraction failed: exit code {}",
            status.code().unwrap_or(-1)
        );
    }

    Ok(())
}

/// Build FFmpeg concat demuxer list content.
/// Returns (concat_content, has_url_segments).
///
/// Rules:
/// - First line is always `ffconcat version 1.0`
/// - HTTPS URLs: `file https://...` (unquoted, bare)
/// - Local NVMe paths: `file '/path/to/file.ts'` (single-quoted, single-quotes escaped as `\'`)
pub fn build_concat_content(segment_paths: &[String]) -> (String, bool) {
    let mut concat_content = String::from("ffconcat version 1.0\n");
    let mut has_url_segments = false;

    for seg in segment_paths {
        if seg.starts_with("http://") || seg.starts_with("https://") {
            concat_content.push_str(&format!("file {}\n", seg));
            has_url_segments = true;
        } else {
            let escaped = seg.replace('\'', "\\'");
            concat_content.push_str(&format!("file '{}'\n", escaped));
        }
    }

    (concat_content, has_url_segments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_concat_content_local_paths() {
        let paths = vec![
            "/mnt/nvme/recordings/stream-1/seg-001.ts".to_string(),
            "/mnt/nvme/recordings/stream-1/seg-002.ts".to_string(),
        ];
        let (content, has_urls) = build_concat_content(&paths);
        assert!(!has_urls);
        assert_eq!(
            content,
            "ffconcat version 1.0\nfile '/mnt/nvme/recordings/stream-1/seg-001.ts'\nfile '/mnt/nvme/recordings/stream-1/seg-002.ts'\n"
        );
    }

    #[test]
    fn test_build_concat_content_with_single_quotes_in_path() {
        let paths = vec![
            "/mnt/nvme/user's recording/segment.ts".to_string(),
        ];
        let (content, has_urls) = build_concat_content(&paths);
        assert!(!has_urls);
        assert_eq!(
            content,
            "ffconcat version 1.0\nfile '/mnt/nvme/user\\'s recording/segment.ts'\n"
        );
    }

    #[test]
    fn test_build_concat_content_presigned_urls() {
        let paths = vec![
            "https://r2.cloudflarestorage.com/bucket/org/seg1.ts?X-Amz-Signature=abc".to_string(),
            "https://r2.cloudflarestorage.com/bucket/org/seg2.ts?X-Amz-Signature=def".to_string(),
        ];
        let (content, has_urls) = build_concat_content(&paths);
        assert!(has_urls);
        assert_eq!(
            content,
            "ffconcat version 1.0\nfile https://r2.cloudflarestorage.com/bucket/org/seg1.ts?X-Amz-Signature=abc\nfile https://r2.cloudflarestorage.com/bucket/org/seg2.ts?X-Amz-Signature=def\n"
        );
    }

    #[test]
    fn test_build_concat_content_mixed_local_and_url() {
        let paths = vec![
            "/mnt/nvme/local.ts".to_string(),
            "https://r2.example.com/archived.ts".to_string(),
        ];
        let (content, has_urls) = build_concat_content(&paths);
        assert!(has_urls);
        assert!(content.contains("file '/mnt/nvme/local.ts'\n"));
        assert!(content.contains("file https://r2.example.com/archived.ts\n"));
    }
}
