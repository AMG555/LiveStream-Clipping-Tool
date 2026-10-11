//! Clip copy job — stream copy with no re-encoding.
//!
//! Used when the user requests a clip with no transformations.
//! FFmpeg command pattern: concat input segments + `-c copy` → MP4 output.
//!
//! This is the fast, cheap path. Always use this when no transform is needed.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{ClipId, ClipVersionId, JobId, OrganizationId, RecordingId, StreamId};
use crate::jobs::JobPriority;

/// Job payload for the `clip-copy` Redis queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipCopyJob {
    /// Unique job identifier. Used for idempotency and status tracking.
    pub id: JobId,

    /// The organization this job belongs to. Used for R2 output path namespacing.
    pub organization_id: OrganizationId,

    /// The clip being created.
    pub clip_id: ClipId,

    /// The specific version being produced.
    pub clip_version_id: ClipVersionId,

    /// The source recording.
    pub recording_id: RecordingId,

    /// The source stream (for locating segments on the correct media node).
    pub stream_id: StreamId,

    /// Wall-clock start of the desired clip range.
    pub start_time: DateTime<Utc>,

    /// Wall-clock end of the desired clip range.
    pub end_time: DateTime<Utc>,

    /// R2 key where the output MP4 should be written.
    /// Pattern: `org/{organization_id}/clips/{clip_id}/v{version}/output.mp4`
    pub output_r2_key: String,

    /// Job priority. clip-copy jobs should default to High.
    #[serde(default)]
    pub priority: JobPriority,

    /// ISO 8601 timestamp when this job was enqueued. Used for SLA monitoring.
    pub enqueued_at: DateTime<Utc>,

    /// Number of times this job has been attempted. Starts at 0.
    #[serde(default)]
    pub attempt: u32,
}

impl ClipCopyJob {
    /// Create a new job with a generated ID and current timestamp.
    pub fn new(
        organization_id: OrganizationId,
        clip_id: ClipId,
        clip_version_id: ClipVersionId,
        recording_id: RecordingId,
        stream_id: StreamId,
        start_time: DateTime<Utc>,
        end_time: DateTime<Utc>,
        output_r2_key: String,
    ) -> Self {
        Self {
            id: JobId::new(),
            organization_id,
            clip_id,
            clip_version_id,
            recording_id,
            stream_id,
            start_time,
            end_time,
            output_r2_key,
            priority: JobPriority::High,
            enqueued_at: Utc::now(),
            attempt: 0,
        }
    }
}
