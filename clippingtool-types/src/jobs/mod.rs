//! Job message types for all Redis queues.
//!
//! These structs are serialized to JSON by `clippingtool-api` when enqueueing jobs,
//! and deserialized by `clippingtool-worker` when consuming them.
//!
//! # Versioning
//!
//! All job structs must be backward compatible. When adding fields:
//! - New fields must be `Option<T>` with `#[serde(default)]`
//! - Never remove or rename existing fields (breaks existing queued messages)
//! - On breaking changes: bump major version, drain queues before deploying

pub mod clip_copy;
pub mod clip_transcode;
pub mod media_processing;
pub mod publishing;
pub mod thumbnail;

pub use clip_copy::ClipCopyJob;
pub use clip_transcode::{ClipTranscodeJob, TranscodeOptions};
pub use media_processing::{MediaProcessingJob, ProcessingOperation};
pub use publishing::PublishingJob;
pub use thumbnail::ThumbnailJob;

use serde::{Deserialize, Serialize};

/// Discriminated union of all job payload types.
/// Used for unified job tracking in `processing_jobs` table.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum JobPayload {
    ClipCopy(ClipCopyJob),
    ClipTranscode(ClipTranscodeJob),
    Thumbnail(ThumbnailJob),
    MediaProcessing(MediaProcessingJob),
    Publishing(PublishingJob),
}

/// Job priority level. Higher priority jobs are dequeued first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum JobPriority {
    High,
    #[default]
    Normal,
    Low,
}
