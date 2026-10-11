//! Chunk-Parallel Re-encode Pipeline (Architecture Revision 2).
//!
//! For clips > 2 minutes (120s):
//! 1. Fast Review Proxy (360p): Generated first so editors can review and headline
//!    immediately without waiting for 1080p/4K master export.
//! 2. Video Chunking: Clip is sliced into 20-30s chunks with forced IDR keyframes.
//! 3. Audio Single-Pass: Audio track is processed in a single pass across the entire
//!    clip to eliminate boundary click/pop/phase artifacts.
//! 4. Seamless Remux: Re-encoded video chunks are concatenated (-c copy) and remuxed
//!    with the master audio track.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use tokio::process::Command;
use tracing::{debug, info};

pub const CHUNK_SPLIT_THRESHOLD_SECS: f64 = 120.0;
pub const TARGET_CHUNK_DURATION_SECS: f64 = 25.0;

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ChunkTask {
    pub chunk_index: usize,
    pub start_sec: f64,
    pub duration_sec: f64,
    pub output_path: PathBuf,
}

pub struct ChunkPipeline;

#[allow(dead_code)]
impl ChunkPipeline {
    /// Calculate whether a clip qualifies for chunk-parallel processing.
    pub fn should_chunk(duration_secs: f64) -> bool {
        duration_secs > CHUNK_SPLIT_THRESHOLD_SECS
    }

    /// Plan chunk slices for a clip of given duration.
    pub fn plan_chunks(
        duration_secs: f64,
        scratch_dir: &Path,
        chunk_target_secs: f64,
    ) -> Vec<ChunkTask> {
        let chunk_dur = if chunk_target_secs <= 0.0 {
            TARGET_CHUNK_DURATION_SECS
        } else {
            chunk_target_secs
        };

        let mut tasks = Vec::new();
        let mut start = 0.0;
        let mut index = 0;

        while start < duration_secs {
            let remaining = duration_secs - start;
            let duration = remaining.min(chunk_dur);
            tasks.push(ChunkTask {
                chunk_index: index,
                start_sec: start,
                duration_sec: duration,
                output_path: scratch_dir.join(format!("chunk_{:04}.mp4", index)),
            });
            start += duration;
            index += 1;
        }

        tasks
    }

    /// Generate a 360p review proxy quickly for instant preview.
    pub async fn generate_review_proxy(
        ffmpeg_path: &str,
        input_path: &Path,
        proxy_output: &Path,
    ) -> Result<()> {
        let status = Command::new(ffmpeg_path)
            .args([
                "-y",
                "-i",
                &input_path.to_string_lossy(),
                "-vf",
                "scale=-2:360",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "28",
                "-c:a",
                "aac",
                "-b:a",
                "96k",
                "-movflags",
                "+faststart",
                &proxy_output.to_string_lossy(),
            ])
            .status()
            .await
            .context("failed spawning ffmpeg review proxy")?;

        if !status.success() {
            anyhow::bail!("ffmpeg review proxy generation failed");
        }

        info!(path = ?proxy_output, "360p review proxy generated successfully");
        Ok(())
    }

    /// Encode an individual video chunk with forced IDR keyframes.
    pub async fn encode_chunk(
        ffmpeg_path: &str,
        input_path: &Path,
        task: &ChunkTask,
    ) -> Result<()> {
        let status = Command::new(ffmpeg_path)
            .args([
                "-y",
                "-ss",
                &format!("{:.3}", task.start_sec),
                "-t",
                &format!("{:.3}", task.duration_sec),
                "-i",
                &input_path.to_string_lossy(),
                "-an", // Video only; audio handled whole-clip
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "20",
                "-force_key_frames",
                "expr:gte(t,n_forced*1)",
                &task.output_path.to_string_lossy(),
            ])
            .status()
            .await
            .context("failed spawning ffmpeg chunk encode")?;

        if !status.success() {
            anyhow::bail!("ffmpeg chunk encode failed for index {}", task.chunk_index);
        }

        debug!(index = task.chunk_index, "chunk encoded successfully");
        Ok(())
    }

    /// Extract and encode whole-clip single-pass audio.
    pub async fn extract_master_audio(
        ffmpeg_path: &str,
        input_path: &Path,
        audio_output: &Path,
    ) -> Result<()> {
        let status = Command::new(ffmpeg_path)
            .args([
                "-y",
                "-i",
                &input_path.to_string_lossy(),
                "-vn",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-ar",
                "48000",
                &audio_output.to_string_lossy(),
            ])
            .status()
            .await
            .context("failed spawning ffmpeg audio extraction")?;

        if !status.success() {
            anyhow::bail!("ffmpeg master audio extraction failed");
        }

        Ok(())
    }

    /// Concatenate video chunks and remux with master audio.
    pub async fn remux_final(
        ffmpeg_path: &str,
        concat_list_path: &Path,
        master_audio: &Path,
        final_output: &Path,
    ) -> Result<()> {
        let status = Command::new(ffmpeg_path)
            .args([
                "-y",
                "-f",
                "concat",
                "-safe",
                "0",
                "-i",
                &concat_list_path.to_string_lossy(),
                "-i",
                &master_audio.to_string_lossy(),
                "-c:v",
                "copy",
                "-c:a",
                "copy",
                "-movflags",
                "+faststart",
                &final_output.to_string_lossy(),
            ])
            .status()
            .await
            .context("failed spawning ffmpeg final remux")?;

        if !status.success() {
            anyhow::bail!("ffmpeg final remux failed");
        }

        info!(path = ?final_output, "chunk-parallel remux complete");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chunk_threshold() {
        assert!(!ChunkPipeline::should_chunk(60.0));
        assert!(!ChunkPipeline::should_chunk(120.0));
        assert!(ChunkPipeline::should_chunk(121.0));
        assert!(ChunkPipeline::should_chunk(300.0));
    }

    #[test]
    fn test_plan_chunks() {
        let scratch = Path::new("/tmp/test");
        let tasks = ChunkPipeline::plan_chunks(70.0, scratch, 25.0);
        assert_eq!(tasks.len(), 3);

        assert_eq!(tasks[0].chunk_index, 0);
        assert_eq!(tasks[0].start_sec, 0.0);
        assert_eq!(tasks[0].duration_sec, 25.0);

        assert_eq!(tasks[1].chunk_index, 1);
        assert_eq!(tasks[1].start_sec, 25.0);
        assert_eq!(tasks[1].duration_sec, 25.0);

        assert_eq!(tasks[2].chunk_index, 2);
        assert_eq!(tasks[2].start_sec, 50.0);
        assert_eq!(tasks[2].duration_sec, 20.0);
    }
}
