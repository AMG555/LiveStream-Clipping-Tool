//! Publishing job — RTMP push to external destinations.
//!
//! Instructs MediaMTX to start (or stop) forwarding a live stream to a
//! YouTube, Facebook, or custom RTMP destination.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::ids::{DestinationId, JobId, OrganizationId, StreamId};
use crate::jobs::JobPriority;

/// Job payload for the `publishing` Redis queue.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishingJob {
    pub id: JobId,
    pub organization_id: OrganizationId,

    /// The stream to publish.
    pub stream_id: StreamId,

    /// The destination to publish to.
    pub destination_id: DestinationId,

    /// The action to perform.
    pub action: PublishingAction,

    /// RTMP destination URL (e.g. `rtmp://a.rtmp.youtube.com/live2`).
    /// Populated by the API from decrypted destination credentials.
    pub rtmp_url: String,

    /// RTMP stream key for the destination.
    /// Populated by the API from decrypted destination credentials.
    pub stream_key: String,

    #[serde(default)]
    pub priority: JobPriority,

    pub enqueued_at: DateTime<Utc>,

    #[serde(default)]
    pub attempt: u32,
}

/// Whether this job starts or stops a publish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishingAction {
    /// Start forwarding the stream to the destination.
    Start,
    /// Stop forwarding the stream to the destination.
    Stop,
}
