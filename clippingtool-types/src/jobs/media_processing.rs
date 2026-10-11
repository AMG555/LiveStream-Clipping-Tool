//! Media processing job — general batch operations.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{JobId, OrganizationId};
use crate::jobs::JobPriority;

/// Job payload for the `media-processing` Redis queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaProcessingJob {
    pub id: JobId,
    pub organization_id: OrganizationId,

    /// R2 key of the source media.
    pub source_r2_key: String,

    /// R2 key where the processed output should be written.
    pub output_r2_key: String,

    /// Ordered list of operations to apply.
    pub operations: Vec<ProcessingOperation>,

    #[serde(default)]
    pub priority: JobPriority,

    pub enqueued_at: DateTime<Utc>,

    #[serde(default)]
    pub attempt: u32,
}

/// A single processing operation within a `MediaProcessingJob`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ProcessingOperation {
    /// Re-encode to a specific format and bitrate.
    Transcode {
        video_bitrate_kbps: Option<u32>,
        audio_bitrate_kbps: Option<u32>,
        format: String,
    },
    /// Trim to a time range (in seconds from start).
    Trim {
        start_secs: f64,
        end_secs: f64,
    },
    /// Scale to target dimensions.
    Scale {
        width: u32,
        height: u32,
    },
    /// Crop to a region.
    Crop {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    /// Overlay a watermark image.
    Watermark {
        r2_key: String,
        x: i32,
        y: i32,
        opacity: f32,
    },
}
