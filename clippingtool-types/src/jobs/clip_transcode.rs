//! Clip transcode job — full decode/filter/encode pipeline.
//!
//! Used when the user requests transformations: crop, scale, aspect ratio change,
//! branding overlay, text burn-in. These are CPU-intensive; use the clip-copy path
//! whenever possible.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{ClipId, ClipVersionId, JobId, OrganizationId, RecordingId, StreamId};
use crate::jobs::JobPriority;

/// Job payload for the `clip-transcode` Redis queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipTranscodeJob {
    pub id: JobId,
    pub organization_id: OrganizationId,
    pub clip_id: ClipId,
    pub clip_version_id: ClipVersionId,
    pub recording_id: RecordingId,
    pub stream_id: StreamId,
    pub start_time: DateTime<Utc>,
    pub end_time: DateTime<Utc>,

    /// R2 key where the output MP4 should be written.
    pub output_r2_key: String,

    /// Transformation operations to apply.
    pub options: TranscodeOptions,

    #[serde(default)]
    pub priority: JobPriority,

    pub enqueued_at: DateTime<Utc>,

    #[serde(default)]
    pub attempt: u32,
}

/// Transformation options for a transcode job.
/// All fields are optional; omitted fields use source defaults.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TranscodeOptions {
    /// Target aspect ratio, e.g. `"16:9"`, `"9:16"`, `"1:1"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,

    /// Target resolution width in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,

    /// Target resolution height in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,

    /// Crop box: [x, y, width, height] in pixels relative to source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crop: Option<[u32; 4]>,

    /// Branding preset ID to apply (logo, watermark, text).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branding_preset_id: Option<String>,

    /// Target video bitrate in kbps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_bitrate_kbps: Option<u32>,

    /// Target audio bitrate in kbps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio_bitrate_kbps: Option<u32>,
}
