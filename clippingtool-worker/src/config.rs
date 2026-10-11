//! Worker configuration.
//!
//! # Worker pool types
//!
//! Each worker binary belongs to exactly one pool, set via `WORKER_POOL_TYPE`:
//!
//! | Pool        | Workload                              | Concurrency guide |
//! |-------------|---------------------------------------|-------------------|
//! | copy        | Stream copy, no encode (cheap)        | 20–50             |
//! | cpu         | H.264/H.265 software encode           | 4–8 per 16 cores  |
//! | gpu         | NVENC/VAAPI hardware encode (Phase 3) | depends on GPU    |
//! | thumbnail   | Frame extraction → JPEG               | 8–16              |
//! | subtitle    | Caption/transcription                 | 4                 |
//! | ai          | AI analysis (Phase 3)                 | 2                 |
//! | export      | Multi-format export bundles           | 2–4               |
//!
//! A server may run multiple worker processes of different types, but each
//! process should belong to one pool so queue routing is clean.

use anyhow::{Context, Result};
use uuid::Uuid;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct Config {
    // ── Worker identity ───────────────────────────────────────────────────────
    /// Unique identifier for this worker instance.
    /// Auto-generated at startup if not set.
    pub worker_id: String,
    pub worker_region: String,

    /// Which processing pool this worker belongs to.
    /// Controls which Redis queues this worker consumes from.
    /// Values: copy | cpu | gpu | thumbnail | subtitle | ai | export
    pub worker_pool_type: WorkerPoolType,

    // ── Redis ─────────────────────────────────────────────────────────────────
    pub redis_url: String,

    // ── Control plane API ─────────────────────────────────────────────────────
    /// Base URL of the Rust control plane API.
    /// Example: `http://10.0.0.1:8080`
    pub control_plane_url: String,
    /// Bearer token issued to this worker for API authentication.
    pub worker_api_token: String,

    // ── R2 storage ────────────────────────────────────────────────────────────
    pub r2_account_id:       String,
    pub r2_access_key_id:    String,
    pub r2_secret_access_key: String,
    pub r2_bucket_name:      String,

    // ── Queue settings ────────────────────────────────────────────────────────
    /// Number of concurrent clip-copy jobs. Default: 20 (lightweight — stream copy).
    pub concurrency_clip_copy: usize,
    /// Number of concurrent clip-transcode jobs. Default: 4 (CPU-intensive).
    pub concurrency_transcode: usize,
    /// Number of concurrent thumbnail jobs. Default: 8.
    pub concurrency_thumbnail: usize,
    /// Job lock TTL in seconds. Jobs not completed within this time are re-queued.
    pub job_lock_ttl_secs: u64,
    /// Max job retry attempts before marking dead.
    pub max_retries: u32,

    // ── FFmpeg ────────────────────────────────────────────────────────────────
    /// Path to ffmpeg binary. Default: `ffmpeg` (must be on PATH).
    pub ffmpeg_path: String,
    /// Path to ffprobe binary. Default: `ffprobe`.
    pub ffprobe_path: String,
    /// Temporary working directory for in-progress jobs. Default: `/tmp/clippingtool`.
    pub work_dir: String,

    // ── Observability ─────────────────────────────────────────────────────────
    pub log_level: String,
}

/// Which processing pool this worker belongs to.
/// Each pool type consumes from a dedicated set of Redis queues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerPoolType {
    /// Stream copy jobs — no re-encoding, very cheap. High concurrency.
    Copy,
    /// CPU software transcoding — H.264/H.265 encode. CPU-bound.
    Cpu,
    /// GPU hardware transcoding — NVENC/VAAPI (Phase 3).
    Gpu,
    /// Thumbnail extraction — frame-grab to JPEG.
    Thumbnail,
    /// Subtitle/caption extraction and burn-in.
    Subtitle,
    /// AI analysis jobs (Phase 3).
    Ai,
    /// Multi-format export bundles.
    Export,
    /// Heavy/long transcode jobs (>10m clips) — high-CPU burst VM.
    Heavy,
    /// Publishing jobs — RTMP push of finished clips to destinations.
    Publishing,
    /// All queues — development / MVP single-worker mode.
    All,
}

impl WorkerPoolType {
    pub fn from_str(s: &str) -> anyhow::Result<Self> {
        match s.to_lowercase().as_str() {
            "copy"        => Ok(Self::Copy),
            "cpu"         => Ok(Self::Cpu),
            "gpu"         => Ok(Self::Gpu),
            "thumbnail"   => Ok(Self::Thumbnail),
            "subtitle"    => Ok(Self::Subtitle),
            "ai"          => Ok(Self::Ai),
            "export"      => Ok(Self::Export),
            "heavy"       => Ok(Self::Heavy),
            "publishing"  => Ok(Self::Publishing),
            "all"         => Ok(Self::All),
            other         => anyhow::bail!(
                "unknown WORKER_POOL_TYPE '{}'. Valid values: copy, cpu, gpu, thumbnail, subtitle, ai, export, heavy, publishing, all",
                other
            ),
        }
    }

    /// Returns the Redis queue names this pool type consumes from.
    pub fn queues(&self) -> Vec<&'static str> {
        use crate::jobs::types::queues;
        match self {
            WorkerPoolType::Copy => vec![
                queues::CLIP_COPY_HIGH,
                queues::CLIP_COPY_NORMAL,
                queues::CLIP_COPY_LOW,
            ],
            WorkerPoolType::Cpu => vec![
                queues::CLIP_TRANSCODE,
            ],
            WorkerPoolType::Gpu => vec![
                // GPU-specific queues (Phase 3)
                // For now, fall back to cpu transcode queue
                queues::CLIP_TRANSCODE,
            ],
            WorkerPoolType::Thumbnail => vec![
                queues::THUMBNAIL,
            ],
            WorkerPoolType::Subtitle => vec![
                queues::CAPTION,
                queues::TRANSCRIPTION,
            ],
            WorkerPoolType::Ai => vec![
                queues::AI_ANALYSIS,
            ],
            WorkerPoolType::Export => vec![
                queues::CLIP_TRANSCODE,
                queues::CLIP_COPY_LOW,
            ],
            WorkerPoolType::Heavy => vec![
                queues::CLIP_TRANSCODE_HEAVY,
            ],
            WorkerPoolType::Publishing => vec![
                queues::PUBLISHING,
            ],
            WorkerPoolType::All => queues::ALL.to_vec(),
        }
    }

    /// Default max concurrency for this pool type.
    pub fn default_concurrency(&self) -> usize {
        match self {
            WorkerPoolType::Copy        => 20,
            WorkerPoolType::Cpu         => 4,
            WorkerPoolType::Gpu         => 8,   // depends on GPU count
            WorkerPoolType::Thumbnail   => 8,
            WorkerPoolType::Subtitle    => 4,
            WorkerPoolType::Ai          => 2,
            WorkerPoolType::Export      => 3,
            WorkerPoolType::Heavy       => 2,
            WorkerPoolType::Publishing  => 4,
            WorkerPoolType::All         => 4,   // conservative for MVP
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            WorkerPoolType::Copy        => "copy",
            WorkerPoolType::Cpu         => "cpu",
            WorkerPoolType::Gpu         => "gpu",
            WorkerPoolType::Thumbnail   => "thumbnail",
            WorkerPoolType::Subtitle    => "subtitle",
            WorkerPoolType::Ai          => "ai",
            WorkerPoolType::Export      => "export",
            WorkerPoolType::Heavy       => "heavy",
            WorkerPoolType::Publishing  => "publishing",
            WorkerPoolType::All         => "all",
        }
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        dotenvy::dotenv().ok();

        let worker_id = std::env::var("WORKER_ID")
            .unwrap_or_else(|_| format!("worker-{}", Uuid::new_v4()));

        let worker_pool_type = WorkerPoolType::from_str(
            &std::env::var("WORKER_POOL_TYPE").unwrap_or_else(|_| "copy".into())
        )?;

        Ok(Self {
            worker_id,
            worker_pool_type,
            worker_region: std::env::var("WORKER_REGION")
                .unwrap_or_else(|_| "default".into()),

            redis_url: std::env::var("REDIS_URL")
                .context("REDIS_URL is required")?,

            control_plane_url: std::env::var("CONTROL_PLANE_URL")
                .context("CONTROL_PLANE_URL is required")?,
            worker_api_token: std::env::var("WORKER_API_TOKEN")
                .context("WORKER_API_TOKEN is required")?,

            r2_account_id: std::env::var("R2_ACCOUNT_ID")
                .unwrap_or_else(|_| "local".into()),
            r2_access_key_id: std::env::var("R2_ACCESS_KEY_ID")
                .unwrap_or_else(|_| "local".into()),
            r2_secret_access_key: std::env::var("R2_SECRET_ACCESS_KEY")
                .unwrap_or_else(|_| "local".into()),
            r2_bucket_name: std::env::var("R2_BUCKET_NAME")
                .unwrap_or_else(|_| "clippingtool-dev".into()),

            concurrency_clip_copy: std::env::var("CONCURRENCY_CLIP_COPY")
                .unwrap_or_else(|_| "20".into())
                .parse()
                .context("CONCURRENCY_CLIP_COPY must be a positive integer")?,
            concurrency_transcode: std::env::var("CONCURRENCY_TRANSCODE")
                .unwrap_or_else(|_| "4".into())
                .parse()
                .context("CONCURRENCY_TRANSCODE must be a positive integer")?,
            concurrency_thumbnail: std::env::var("CONCURRENCY_THUMBNAIL")
                .unwrap_or_else(|_| "8".into())
                .parse()
                .context("CONCURRENCY_THUMBNAIL must be a positive integer")?,
            job_lock_ttl_secs: std::env::var("JOB_LOCK_TTL_SECS")
                .unwrap_or_else(|_| "300".into())
                .parse()
                .context("JOB_LOCK_TTL_SECS must be a positive integer")?,
            max_retries: std::env::var("MAX_RETRIES")
                .unwrap_or_else(|_| "3".into())
                .parse()
                .context("MAX_RETRIES must be a positive integer")?,

            ffmpeg_path: std::env::var("FFMPEG_PATH")
                .unwrap_or_else(|_| "ffmpeg".into()),
            ffprobe_path: std::env::var("FFPROBE_PATH")
                .unwrap_or_else(|_| "ffprobe".into()),
            work_dir: std::env::var("WORK_DIR")
                .unwrap_or_else(|_| "/tmp/clippingtool".into()),

            log_level: std::env::var("LOG_LEVEL")
                .unwrap_or_else(|_| "info".into()),
        })
    }

    /// R2 endpoint URL in S3-compatible format.
    pub fn r2_endpoint(&self) -> String {
        format!("https://{}.r2.cloudflarestorage.com", self.r2_account_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_worker_pool_type_from_str() {
        assert_eq!(WorkerPoolType::from_str("copy").unwrap(), WorkerPoolType::Copy);
        assert_eq!(WorkerPoolType::from_str("COPY").unwrap(), WorkerPoolType::Copy);
        assert_eq!(WorkerPoolType::from_str("cpu").unwrap(), WorkerPoolType::Cpu);
        assert_eq!(WorkerPoolType::from_str("thumbnail").unwrap(), WorkerPoolType::Thumbnail);
        assert_eq!(WorkerPoolType::from_str("all").unwrap(), WorkerPoolType::All);
        assert!(WorkerPoolType::from_str("invalid_pool").is_err());
    }

    #[test]
    fn test_worker_pool_type_queues() {
        let copy_queues = WorkerPoolType::Copy.queues();
        assert_eq!(copy_queues.len(), 3);
        assert!(copy_queues.contains(&"ct:queue:clip-copy-high"));
        assert!(copy_queues.contains(&"ct:queue:clip-copy-normal"));
        assert!(copy_queues.contains(&"ct:queue:clip-copy-low"));

        let cpu_queues = WorkerPoolType::Cpu.queues();
        assert_eq!(cpu_queues, vec!["ct:queue:clip-transcode"]);

        let heavy_queues = WorkerPoolType::Heavy.queues();
        assert_eq!(heavy_queues, vec!["ct:queue:clip-transcode-heavy"]);

        let all_queues = WorkerPoolType::All.queues();
        assert_eq!(all_queues.len(), 11);
    }

    #[test]
    fn test_worker_pool_type_concurrency() {
        assert_eq!(WorkerPoolType::Copy.default_concurrency(), 20);
        assert_eq!(WorkerPoolType::Cpu.default_concurrency(), 4);
        assert_eq!(WorkerPoolType::Heavy.default_concurrency(), 2);
        assert_eq!(WorkerPoolType::Thumbnail.default_concurrency(), 8);
        assert_eq!(WorkerPoolType::All.default_concurrency(), 4);
    }

    #[test]
    fn test_r2_endpoint_format() {
        let cfg = Config {
            worker_id: "w-01".into(),
            worker_pool_type: WorkerPoolType::All,
            worker_region: "in-bom".into(),
            redis_url: "redis://127.0.0.1:6379".into(),
            control_plane_url: "http://127.0.0.1:8080".into(),
            worker_api_token: "token".into(),
            r2_account_id: "acct123".into(),
            r2_access_key_id: "key".into(),
            r2_secret_access_key: "secret".into(),
            r2_bucket_name: "bucket".into(),
            concurrency_clip_copy: 20,
            concurrency_transcode: 4,
            concurrency_thumbnail: 8,
            job_lock_ttl_secs: 300,
            max_retries: 3,
            ffmpeg_path: "ffmpeg".into(),
            ffprobe_path: "ffprobe".into(),
            work_dir: "/tmp".into(),
            log_level: "info".into(),
        };
        assert_eq!(cfg.r2_endpoint(), "https://acct123.r2.cloudflarestorage.com");
    }
}
