//! Job types consumed from Redis queues.
//!
//! Each job type maps to a specific Redis queue:
//!
//! | Job type             | Queue              | Concurrency |
//! |----------------------|--------------------|-------------|
//! | ClipCopy             | clip-copy-high/normal/low | 20   |
//! | ClipTranscode        | clip-transcode     | 4           |
//! | Thumbnail            | thumbnail          | 8           |
//! | Caption              | caption            | 4           |
//! | Transcription        | transcription      | 2           |
//! | AiAnalysis           | ai-analysis        | 2           |
//! | Webhook              | webhooks           | 16          |
//!
//! All job payloads are JSON-serialized and stored in Redis lists.
//! Workers use BLPOP (blocking left pop) with a timeout.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Priority levels for clip-copy jobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    High,
    Normal,
    Low,
}

impl Priority {
    pub fn queue_name(&self, base: &str) -> String {
        match self {
            Priority::High   => format!("{}-high", base),
            Priority::Normal => format!("{}-normal", base),
            Priority::Low    => format!("{}-low", base),
        }
    }
}

/// A job envelope stored in Redis.
/// All job types share this wrapper for queue management.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobEnvelope {
    pub job_id:          Uuid,
    pub organization_id: Uuid,
    pub job_type:        String,
    pub attempts:        u32,
    /// Maximum number of attempts before the job is dead-lettered.
    /// Aliased as both `max_retries` and `max_attempts` for backward compatibility
    /// with jobs enqueued before this field was renamed.
    #[serde(alias = "max_attempts", default = "default_max_retries")]
    pub max_retries:     u32,
    pub enqueued_at:     String, // ISO 8601
    /// The Redis queue this job was popped from.
    /// Used for re-queuing on failure. None = use consumer label.
    #[serde(default)]
    pub queue_name:      Option<String>,
    /// Optional W3C traceparent or distributed trace identifier.
    #[serde(default)]
    pub trace_id:        Option<String>,
    pub payload:         serde_json::Value,
}

fn default_max_retries() -> u32 { 3 }

impl JobEnvelope {
    /// Returns true when the job has exhausted all retry attempts.
    pub fn is_exhausted(&self) -> bool {
        self.attempts >= self.max_retries
    }
}

// ── Clip copy job ─────────────────────────────────────────────────────────────

/// Clip copy job: extract a time range from source segments using stream copy
/// (no re-encoding). The fastest and cheapest operation.
///
/// Output: MP4 container via `-c copy -movflags faststart`.
///
/// # Segment paths format
///
/// `segment_paths` contains an ordered list of sources for the FFmpeg concat demuxer.
/// Each entry is either:
///
/// - A local NVMe path: `/mnt/nvme/recordings/stream-uuid/11-15-00.ts`
/// - An R2 presigned HTTPS URL: `https://r2.cloudflarestorage.com/bucket/org/.../seg.ts?X-Amz-Signature=...`
///
/// **FFmpeg handles both transparently** as input sources.
/// However, the `ffconcat` format differs slightly:
/// - Local paths: wrapped in single quotes → `file '/path/to/file.ts'`
/// - HTTPS URLs: written bare, no quotes → `file https://...`
///
/// The worker's `clip_copy.rs` detects URLs by the `http` prefix and formats accordingly.
///
/// Archived segments (from R2) may add latency due to download time.
/// `has_archived_segments = true` signals the worker to expect this.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipCopyPayload {
    pub clip_id:         Uuid,
    pub organization_id: Uuid,

    /// Ordered segment sources. Entries are NVMe paths or presigned R2 URLs.
    /// See doc comment above for `ffconcat` formatting rules.
    pub segment_paths:   Vec<String>,

    /// Start offset in the first segment (seconds from segment start).
    /// 0.0 if the clip starts at the very beginning of the first segment.
    pub start_offset_secs: f64,

    /// End offset in the last segment (seconds from segment start).
    /// Equals the full segment duration if the clip ends at or after the last segment.
    pub end_offset_secs:   f64,

    /// Total clip duration in seconds (derived from wall-clock range).
    pub duration_secs:     f64,

    /// True if any segment in `segment_paths` is an R2 presigned URL (archived).
    /// Used for metrics and to set appropriate FFmpeg network timeout flags.
    #[serde(default)]
    pub has_archived_segments: bool,

    /// R2 object key for the output MP4.
    pub output_key:        String,

    /// Whether to generate a thumbnail after clipping.
    pub generate_thumbnail: bool,

    pub priority: Priority,
}

// ── Clip transcode job ────────────────────────────────────────────────────────

/// Video encoding preset.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoPreset {
    /// H.264 baseline, good compatibility.
    H264Baseline,
    /// H.264 high, good quality/size balance.
    H264High,
    /// H.265/HEVC, better compression.
    H265,
    /// VP9, royalty-free.
    Vp9,
}

/// Output resolution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Resolution {
    pub width:  u32,
    pub height: u32,
}

impl Resolution {
    pub fn to_filter_string(&self) -> String {
        format!("scale={}:{}", self.width, self.height)
    }
}

/// Clip transcode job: full decode → filter → encode pipeline.
/// Used when the user requests crop, scale, text overlay, logo, or format change.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipTranscodePayload {
    pub clip_id:         Uuid,
    pub organization_id: Uuid,
    /// Source file — either an NVMe path or a previously-created clip in R2.
    pub source_path:     String,
    /// Target resolution. `None` = keep source resolution.
    pub resolution:      Option<Resolution>,
    /// Target aspect ratio string (e.g. "9:16", "1:1", "16:9"). `None` = keep source.
    pub aspect_ratio:    Option<String>,
    /// Crop filter string (FFmpeg syntax). `None` = no crop.
    pub crop_filter:     Option<String>,
    /// Logo overlay R2 key. `None` = no logo.
    pub logo_key:        Option<String>,
    /// Logo position string ("top_left", "top_right", "bottom_left", "bottom_right").
    pub logo_position:   Option<String>,
    /// Text overlay. `None` = no text.
    pub text_overlay:    Option<TextOverlay>,
    /// Output video preset.
    pub video_preset:    VideoPreset,
    /// Output CRF (quality). Lower = better quality, larger file. Range: 18–28.
    pub crf:             u8,
    /// Output audio bitrate in kbps. Default: 128.
    pub audio_bitrate_kbps: u32,
    /// Source audio codec name (e.g. "aac", "mp3"). Used to decide whether to
    /// copy audio or re-encode. `None` = re-encode unconditionally.
    #[serde(default)]
    pub source_audio_codec: Option<String>,
    /// Source audio sample rate in Hz (e.g. 48000). Used alongside
    /// `source_audio_codec` to detect copy-eligible audio.
    #[serde(default)]
    pub source_audio_sample_rate: Option<u32>,
    /// R2 object key for the transcoded output.
    pub output_key:      String,
    pub generate_thumbnail: bool,
}

/// Text overlay configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextOverlay {
    pub text:      String,
    pub font_size: u32,
    pub color:     String,   // hex color, e.g. "white" or "#FFFFFF"
    pub position:  String,   // "top", "bottom", "center"
    pub background_opacity: f32,
}

// ── Thumbnail job ─────────────────────────────────────────────────────────────

/// Extract a thumbnail frame from a video file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThumbnailPayload {
    pub clip_id:         Uuid,
    pub organization_id: Uuid,
    /// Source video path (NVMe or R2 presigned URL).
    pub source_path:     String,
    /// Offset into the video to extract the frame (seconds).
    pub offset_secs:     f64,
    /// Output width in pixels. Height auto-calculated to maintain aspect ratio.
    pub width:           u32,
    /// R2 object key for the JPEG thumbnail.
    pub output_key:      String,
    /// JPEG quality (1-100). Default: 85.
    pub quality:         u8,
}

// ── Webhook job ───────────────────────────────────────────────────────────────

/// Deliver a webhook notification to a customer endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookPayload {
    pub organization_id: Uuid,
    pub endpoint_url:    String,
    pub event_type:      String,
    pub payload:         serde_json::Value,
    /// HMAC-SHA256 signing secret (from organization webhook config).
    pub signing_secret:  String,
}

// ── Queue names ───────────────────────────────────────────────────────────────

/// All Redis queue names used by the worker system.
pub mod queues {
    pub const CLIP_COPY_HIGH:   &str = "ct:queue:clip-copy-high";
    pub const CLIP_COPY_NORMAL: &str = "ct:queue:clip-copy-normal";
    pub const CLIP_COPY_LOW:    &str = "ct:queue:clip-copy-low";
    pub const CLIP_TRANSCODE:         &str = "ct:queue:clip-transcode";
    pub const CLIP_TRANSCODE_HEAVY:   &str = "ct:queue:clip-transcode-heavy";
    pub const THUMBNAIL:              &str = "ct:queue:thumbnail";
    pub const CAPTION:                &str = "ct:queue:caption";
    pub const TRANSCRIPTION:          &str = "ct:queue:transcription";
    pub const AI_ANALYSIS:            &str = "ct:queue:ai-analysis";
    pub const WEBHOOKS:               &str = "ct:queue:webhooks";

    /// Publishing jobs — RTMP push of finished clips to destinations.
    pub const PUBLISHING:             &str = "ct:queue:publishing";

    /// Dead letter queue — jobs that exhausted all retries.
    pub const DEAD_LETTER:            &str = "ct:queue:dead-letter";

    /// All queues in priority order (highest priority first).
    /// Used by WorkerPoolType::All (MVP single-worker mode).
    pub const ALL: &[&str] = &[
        CLIP_COPY_HIGH,
        CLIP_COPY_NORMAL,
        CLIP_COPY_LOW,
        CLIP_TRANSCODE,
        CLIP_TRANSCODE_HEAVY,
        THUMBNAIL,
        CAPTION,
        TRANSCRIPTION,
        AI_ANALYSIS,
        PUBLISHING,
        WEBHOOKS,
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_priority_queue_names() {
        assert_eq!(Priority::High.queue_name("test"), "test-high");
        assert_eq!(Priority::Normal.queue_name("test"), "test-normal");
        assert_eq!(Priority::Low.queue_name("test"), "test-low");
    }

    #[test]
    fn test_resolution_filter_string() {
        let res = Resolution { width: 1920, height: 1080 };
        assert_eq!(res.to_filter_string(), "scale=1920:1080");
    }

    #[test]
    fn test_job_envelope_deserialization_with_alias() {
        let raw = serde_json::json!({
            "job_id": Uuid::new_v4().to_string(),
            "organization_id": Uuid::new_v4().to_string(),
            "job_type": "clip_copy",
            "attempts": 1,
            "max_attempts": 5,
            "enqueued_at": "2026-09-29T12:00:00Z",
            "payload": {
                "clip_id": Uuid::new_v4().to_string(),
                "organization_id": Uuid::new_v4().to_string(),
                "segment_paths": ["/mnt/nvme/seg1.ts"],
                "start_offset_secs": 0.0,
                "end_offset_secs": 60.0,
                "duration_secs": 60.0,
                "output_key": "org/test/clip.mp4",
                "has_archived_segments": false,
                "generate_thumbnail": true,
                "priority": "normal"
            }
        });

        let envelope: JobEnvelope = serde_json::from_value(raw).unwrap();
        assert_eq!(envelope.job_type, "clip_copy");
        assert_eq!(envelope.attempts, 1);
        assert_eq!(envelope.max_retries, 5);

        let copy_payload: ClipCopyPayload = serde_json::from_value(envelope.payload).unwrap();
        assert_eq!(copy_payload.segment_paths.len(), 1);
        assert_eq!(copy_payload.duration_secs, 60.0);
        assert!(copy_payload.generate_thumbnail);
    }
}
