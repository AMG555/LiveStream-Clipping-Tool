//! In-process domain event bus.
//!
//! Domain events are the backbone of inter-service communication.
//! They decouple producers (orchestrator, API handlers) from consumers
//! (usage metering, notifications, audit log, analytics).
//!
//! # MVP implementation
//! Uses a Tokio broadcast channel for in-process fanout.
//! Multiple consumers (usage meter, notification service, etc.) each hold
//! a `Receiver` and process events independently.
//!
//! # Scale path
//! When the API runs as multiple instances, events need to cross instance
//! boundaries. Replace `tokio::sync::broadcast` with Redis Pub/Sub in Phase 2:
//!   `event_bus.publish(event)` → Redis PUBLISH clippingtool:events <json>
//!   consumer.subscribe()      → Redis SUBSCRIBE clippingtool:events
//!
//! The `DomainEvent` enum and `EventBus` interface do not change — only the
//! transport layer changes. All consumers keep their same `Receiver<DomainEvent>` API.
//!
//! # Usage
//! ```ignore
//! // In main.rs:
//! let event_bus = Arc::new(EventBus::new(1024));
//! let usage_rx  = event_bus.subscribe();
//! let notif_rx  = event_bus.subscribe();
//!
//! // Producer (in handler or service):
//! event_bus.publish(DomainEvent::StreamStarted { ... })?;
//!
//! // Consumer (in background task):
//! while let Ok(event) = usage_rx.recv().await { ... }
//! ```

use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;
use uuid::Uuid;

// ── Domain events ─────────────────────────────────────────────────────────────

/// All domain events that flow through the event bus.
///
/// Naming convention: `<Noun>.<PastTense>` (e.g. `Stream.Started`).
/// Events are immutable facts — they describe what happened, not what to do.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event_type", rename_all = "snake_case")]
pub enum DomainEvent {
    // ── Stream lifecycle ─────────────────────────────────────────────────────
    StreamCreated {
        stream_id:       Uuid,
        organization_id: Uuid,
        node_id:         Uuid,
    },
    StreamStarted {
        stream_id:       Uuid,
        organization_id: Uuid,
        node_id:         Uuid,
    },
    StreamStopped {
        stream_id:       Uuid,
        organization_id: Uuid,
        node_id:         Uuid,
    },
    StreamDegraded {
        stream_id:       Uuid,
        organization_id: Uuid,
        node_id:         Uuid,
        reason:          String,
    },
    StreamFailed {
        stream_id:       Uuid,
        organization_id: Uuid,
        node_id:         Option<Uuid>,
        reason:          String,
    },
    StreamDeleted {
        stream_id:       Uuid,
        organization_id: Uuid,
    },
    StreamFailoverTriggered {
        stream_id:       Uuid,
        organization_id: Uuid,
        from_node_id:    Uuid,
        to_node_id:      Uuid,
        reason:          String,
    },
    /// User/operator has requested that the stream become live.
    /// The reconciler will act on desired_state = 'live'.
    StreamStartRequested {
        stream_id:       Uuid,
        organization_id: Uuid,
    },
    /// User/operator has requested that the stream stop.
    /// The reconciler will act on desired_state = 'stopped'.
    StreamStopRequested {
        stream_id:       Uuid,
        organization_id: Uuid,
    },

    // ── Recording ────────────────────────────────────────────────────────────
    RecordingStarted {
        recording_id:    Uuid,
        stream_id:       Uuid,
        organization_id: Uuid,
        node_id:         Uuid,
    },
    RecordingCompleted {
        recording_id:    Uuid,
        stream_id:       Uuid,
        organization_id: Uuid,
        duration_secs:   u64,
    },
    RecordingSegmentArchived {
        segment_id:      Uuid,
        stream_id:       Uuid,
        organization_id: Uuid,
        storage_key:     String,
        size_bytes:      u64,
    },
    RecordingSuspended {
        stream_id:       Uuid,
        organization_id: Uuid,
        node_id:         Uuid,
        reason:          String,
    },
    HourlyManifestSealed {
        stream_id:       Uuid,
        organization_id: Uuid,
        hour_timestamp:  chrono::DateTime<chrono::Utc>,
        manifest_key:    String,
        segment_count:   u32,
        total_bytes:     u64,
    },
    SignalAlert {
        stream_id:       Uuid,
        organization_id: Uuid,
        alert_type:      String, // "black_frames" | "frozen_video" | "silent_audio"
        details:         String,
        start_pts:       i64,
        duration_ms:     u64,
    },

    // ── Clips ────────────────────────────────────────────────────────────────
    ClipCreated {
        clip_id:         Uuid,
        organization_id: Uuid,
        created_by:      Uuid,
        duration_secs:   u64,
    },
    ClipProcessingStarted {
        clip_id:         Uuid,
        organization_id: Uuid,
        job_type:        String, // copy | transcode
    },
    ClipReady {
        clip_id:         Uuid,
        organization_id: Uuid,
        output_key:      String,
        size_bytes:      u64,
    },
    ClipFailed {
        clip_id:         Uuid,
        organization_id: Uuid,
        reason:          String,
    },
    ClipDeleted {
        clip_id:         Uuid,
        organization_id: Uuid,
    },

    // ── Publishing ───────────────────────────────────────────────────────────
    PublishingJobStarted {
        job_id:          Uuid,
        clip_id:         Uuid,
        destination_id:  Uuid,
        organization_id: Uuid,
    },
    PublishingJobCompleted {
        job_id:          Uuid,
        organization_id: Uuid,
    },
    PublishingJobFailed {
        job_id:          Uuid,
        organization_id: Uuid,
        reason:          String,
    },

    // ── Usage metering ───────────────────────────────────────────────────────
    /// Emitted every minute for each live stream. Drives billing.
    StreamMinuteTick {
        stream_id:       Uuid,
        organization_id: Uuid,
        node_id:         Uuid,
    },

    // ── Storage ──────────────────────────────────────────────────────────────
    StorageAdded {
        organization_id: Uuid,
        resource_type:   String,
        resource_id:     Uuid,
        bytes:           u64,
        storage_key:     String,
    },
    StorageRemoved {
        organization_id: Uuid,
        resource_type:   String,
        resource_id:     Uuid,
        bytes:           u64,
    },

    // ── Media node health ────────────────────────────────────────────────────
    NodeWentUnhealthy {
        node_id:         Uuid,
        reason:          String,
        affected_streams: Vec<Uuid>,
    },
    NodeRecovered {
        node_id: Uuid,
    },
}

impl DomainEvent {
    /// Returns the organization_id associated with this event, if any.
    pub fn organization_id(&self) -> Option<Uuid> {
        match self {
            DomainEvent::StreamCreated { organization_id, .. }           => Some(*organization_id),
            DomainEvent::StreamStarted { organization_id, .. }           => Some(*organization_id),
            DomainEvent::StreamStopped { organization_id, .. }           => Some(*organization_id),
            DomainEvent::StreamDegraded { organization_id, .. }          => Some(*organization_id),
            DomainEvent::StreamFailed { organization_id, .. }            => Some(*organization_id),
            DomainEvent::StreamDeleted { organization_id, .. }           => Some(*organization_id),
            DomainEvent::StreamFailoverTriggered { organization_id, .. } => Some(*organization_id),
            DomainEvent::StreamStartRequested { organization_id, .. }    => Some(*organization_id),
            DomainEvent::StreamStopRequested { organization_id, .. }     => Some(*organization_id),
            DomainEvent::RecordingStarted { organization_id, .. }        => Some(*organization_id),
            DomainEvent::RecordingCompleted { organization_id, .. }      => Some(*organization_id),
            DomainEvent::RecordingSegmentArchived { organization_id, .. }=> Some(*organization_id),
            DomainEvent::RecordingSuspended { organization_id, .. }      => Some(*organization_id),
            DomainEvent::HourlyManifestSealed { organization_id, .. }    => Some(*organization_id),
            DomainEvent::SignalAlert { organization_id, .. }             => Some(*organization_id),
            DomainEvent::ClipCreated { organization_id, .. }             => Some(*organization_id),
            DomainEvent::ClipProcessingStarted { organization_id, .. }   => Some(*organization_id),
            DomainEvent::ClipReady { organization_id, .. }               => Some(*organization_id),
            DomainEvent::ClipFailed { organization_id, .. }              => Some(*organization_id),
            DomainEvent::ClipDeleted { organization_id, .. }             => Some(*organization_id),
            DomainEvent::PublishingJobStarted { organization_id, .. }    => Some(*organization_id),
            DomainEvent::PublishingJobCompleted { organization_id, .. }  => Some(*organization_id),
            DomainEvent::PublishingJobFailed { organization_id, .. }     => Some(*organization_id),
            DomainEvent::StreamMinuteTick { organization_id, .. }        => Some(*organization_id),
            DomainEvent::StorageAdded { organization_id, .. }            => Some(*organization_id),
            DomainEvent::StorageRemoved { organization_id, .. }          => Some(*organization_id),
            DomainEvent::NodeWentUnhealthy { .. }                        => None,
            DomainEvent::NodeRecovered { .. }                            => None,
        }
    }

    /// Returns a short string identifier for metrics and logging.
    pub fn event_name(&self) -> &'static str {
        match self {
            DomainEvent::StreamCreated { .. }             => "stream.created",
            DomainEvent::StreamStarted { .. }             => "stream.started",
            DomainEvent::StreamStopped { .. }             => "stream.stopped",
            DomainEvent::StreamDegraded { .. }            => "stream.degraded",
            DomainEvent::StreamFailed { .. }              => "stream.failed",
            DomainEvent::StreamDeleted { .. }             => "stream.deleted",
            DomainEvent::StreamFailoverTriggered { .. }   => "stream.failover_triggered",
            DomainEvent::StreamStartRequested { .. }      => "stream.start_requested",
            DomainEvent::StreamStopRequested { .. }       => "stream.stop_requested",
            DomainEvent::RecordingStarted { .. }          => "recording.started",
            DomainEvent::RecordingCompleted { .. }        => "recording.completed",
            DomainEvent::RecordingSegmentArchived { .. }  => "recording.segment_archived",
            DomainEvent::RecordingSuspended { .. }        => "recording.suspended",
            DomainEvent::HourlyManifestSealed { .. }      => "recording.manifest_sealed",
            DomainEvent::SignalAlert { .. }               => "signal.alert",
            DomainEvent::ClipCreated { .. }               => "clip.created",
            DomainEvent::ClipProcessingStarted { .. }     => "clip.processing_started",
            DomainEvent::ClipReady { .. }                 => "clip.ready",
            DomainEvent::ClipFailed { .. }                => "clip.failed",
            DomainEvent::ClipDeleted { .. }               => "clip.deleted",
            DomainEvent::PublishingJobStarted { .. }      => "publishing.started",
            DomainEvent::PublishingJobCompleted { .. }    => "publishing.completed",
            DomainEvent::PublishingJobFailed { .. }       => "publishing.failed",
            DomainEvent::StreamMinuteTick { .. }          => "usage.stream_minute",
            DomainEvent::StorageAdded { .. }              => "storage.added",
            DomainEvent::StorageRemoved { .. }            => "storage.removed",
            DomainEvent::NodeWentUnhealthy { .. }         => "node.unhealthy",
            DomainEvent::NodeRecovered { .. }             => "node.recovered",
        }
    }
}

// ── Event bus ─────────────────────────────────────────────────────────────────

/// In-process broadcast event bus.
///
/// Clone is cheap — the sender is Arc-backed.
/// Each `subscribe()` call returns an independent receiver.
#[derive(Debug, Clone)]
pub struct EventBus {
    sender: broadcast::Sender<DomainEvent>,
}

impl EventBus {
    /// Create a new event bus with the given channel capacity.
    /// Capacity should be large enough that slow consumers don't lose events.
    /// Recommended: 1024–4096 for the MVP.
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self { sender }
    }

    /// Publish a domain event to all subscribers.
    /// Returns the number of active subscribers that received the event.
    ///
    /// Returns `Err` only if there are no active subscribers (lagged receiver),
    /// which is non-fatal — the event is logged and dropped.
    pub fn publish(&self, event: DomainEvent) -> Result<usize, broadcast::error::SendError<DomainEvent>> {
        tracing::debug!(event = event.event_name(), "event_bus: publishing");
        self.sender.send(event).map_err(|e| {
            tracing::warn!(
                "event_bus: no active subscribers — event dropped ({})",
                e.0.event_name()
            );
            e
        })
    }

    /// Subscribe to the event bus. Each subscriber gets all events published
    /// after the subscription was created. Events published before subscription
    /// are not replayed.
    pub fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.sender.subscribe()
    }

    /// Returns the number of active subscribers.
    pub fn subscriber_count(&self) -> usize {
        self.sender.receiver_count()
    }
}

/// Shared, cloneable reference to the event bus.
pub type SharedEventBus = Arc<EventBus>;

/// Create a new event bus wrapped in an Arc.
pub fn new_event_bus(capacity: usize) -> SharedEventBus {
    Arc::new(EventBus::new(capacity))
}
