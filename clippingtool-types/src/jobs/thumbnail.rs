//! Thumbnail extraction job.
//!
//! Extracts a single frame from a video asset at a specific timestamp.
//! FFmpeg command pattern: `-ss {timestamp} -vframes 1 -q:v 2 output.jpg`

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{AssetId, JobId, OrganizationId};
use crate::jobs::JobPriority;

/// Job payload for the `thumbnail` Redis queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThumbnailJob {
    pub id: JobId,
    pub organization_id: OrganizationId,

    /// The asset to extract a thumbnail from.
    pub asset_id: AssetId,

    /// R2 key of the source video.
    pub source_r2_key: String,

    /// Timestamp in seconds from the start of the video.
    pub timestamp_secs: f64,

    /// R2 key where the output image should be written.
    /// Pattern: `org/{organization_id}/thumbnails/{asset_id}/{size}.jpg`
    pub output_r2_key: String,

    /// Target width in pixels. Height scales proportionally unless both are specified.
    #[serde(default = "default_thumbnail_width")]
    pub width: u32,

    /// Target height in pixels. If 0, scales proportionally to width.
    #[serde(default)]
    pub height: u32,

    #[serde(default)]
    pub priority: JobPriority,

    pub enqueued_at: DateTime<Utc>,

    #[serde(default)]
    pub attempt: u32,
}

fn default_thumbnail_width() -> u32 {
    640
}
