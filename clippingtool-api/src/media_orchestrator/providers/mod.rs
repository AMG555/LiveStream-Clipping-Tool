//! Media Provider abstraction layer.
//!
//! The orchestrator speaks in *media resource terms* — `CreateStream`, `StartStream`,
//! `StopStream` — and never calls `mediamtx.createPath()` or `antmedia.createBroadcast()`
//! directly. Every concrete provider (MediaMTX, Ant Media, future providers) must
//! implement the `MediaProvider` trait defined here.
//!
//! # Provider selection
//! The `OrchestratorService` resolves which concrete provider to use based on the
//! `provider` column on the `media_nodes` row.
//!
//! # Capability discovery
//! Providers expose a `MediaCapabilities` struct rather than forcing identical feature
//! sets. The orchestrator checks capabilities before dispatching commands that may not
//! be universally supported.

pub mod mediamtx;
pub mod antmedia;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use anyhow::Result;

// ── Capability flags ──────────────────────────────────────────────────────────

/// Describes what a media provider node is capable of.
/// Populated from provider self-report + known static capabilities.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaCapabilities {
    /// Accepts RTMP ingest.
    pub rtmp_ingest: bool,
    /// Serves HLS playback.
    pub hls_playback: bool,
    /// Supports SRT ingest.
    pub srt_ingest: bool,
    /// Supports WebRTC publish/subscribe.
    pub webrtc: bool,
    /// Can forward a stream to an external RTMP destination (e.g. YouTube).
    pub rtmp_forwarding: bool,
    /// Supports server-side rolling recording to disk.
    pub server_side_recording: bool,
    /// Maximum concurrent streams this node is configured to accept (capacity cap).
    pub max_streams: u32,
    /// Provider type string (for logging and routing decisions).
    pub provider_type: ProviderType,
}

impl Default for MediaCapabilities {
    fn default() -> Self {
        Self {
            rtmp_ingest:              true,
            hls_playback:             true,
            srt_ingest:               false,
            webrtc:                   false,
            rtmp_forwarding:          true,
            server_side_recording:    true,
            max_streams:              20,
            provider_type:            ProviderType::MediaMtx,
        }
    }
}

/// Which media server software runs on this node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderType {
    MediaMtx,
    AntMedia,
}

impl std::fmt::Display for ProviderType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProviderType::MediaMtx => write!(f, "mediamtx"),
            ProviderType::AntMedia => write!(f, "antmedia"),
        }
    }
}

// ── Domain commands ───────────────────────────────────────────────────────────

/// Instruction to create a stream path/broadcast on a media node.
#[derive(Debug, Clone)]
pub struct CreateStreamCommand {
    /// ClippingTool stream UUID — used as the path/broadcast ID on the node.
    pub stream_id: Uuid,
    /// Organization this stream belongs to (for logging and namespacing).
    pub organization_id: Uuid,
    /// Human-readable name for the stream.
    pub name: String,
    /// The secret RTMP stream key the encoder must send.
    pub stream_key: String,
    /// Optional maximum bitrate enforcement (kbps). `None` = no limit.
    pub max_bitrate_kbps: Option<u32>,
    /// Whether the node should start recording to local NVMe immediately.
    pub enable_recording: bool,
    /// RTMP forwarding destinations (e.g. YouTube, Facebook). Empty = no forwarding.
    pub forward_to: Vec<ForwardDestination>,
}

/// An RTMP forwarding target.
#[derive(Debug, Clone)]
pub struct ForwardDestination {
    /// Destination identifier (e.g. "youtube", "facebook", or a UUID).
    pub id:   String,
    /// Full RTMP URL including stream key. Must be stored encrypted at rest.
    pub url:  String,
}

/// Instruction to delete a stream path/broadcast from a media node.
///
/// `stream_key` is required to build the correct MediaMTX path name (`live/<key>`).
/// The orchestrator always has this — it comes from the `streams` table.
#[derive(Debug, Clone)]
pub struct DeleteStreamCommand {
    pub stream_id:  Uuid,
    /// The stream key — used to construct `live/<stream_key>` path in MediaMTX.
    /// Must match the key used in `CreateStreamCommand` exactly.
    pub stream_key: String,
}

/// Instruction to add an RTMP forwarding target to an existing stream.
#[derive(Debug, Clone)]
pub struct AddForwardingCommand {
    pub stream_id:   Uuid,
    pub destination: ForwardDestination,
}

/// Instruction to remove an RTMP forwarding target from an existing stream.
#[derive(Debug, Clone)]
pub struct RemoveForwardingCommand {
    pub stream_id:      Uuid,
    pub destination_id: String,
}

// ── Domain response types ─────────────────────────────────────────────────────

/// Result returned after creating a stream on a media node.
#[derive(Debug, Clone)]
pub struct CreatedStream {
    /// Full RTMP ingest URL: `rtmp://<host>:1935/live/<stream_key>`
    pub rtmp_ingest_url:  String,
    /// Full SRT ingest URL: `srt://<host>:<srt_port>?streamid=live/<stream_key>`
    /// `None` if the provider does not support SRT.
    pub srt_ingest_url:   Option<String>,
    /// Full HLS playback URL: `http://<host>:8888/live/<stream_key>/index.m3u8`
    pub hls_playback_url: String,
}

/// Live status snapshot reported by a media node for one stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamStatus {
    pub stream_id:    Uuid,
    /// Whether the stream is currently receiving active data from an encoder.
    pub is_live:      bool,
    /// Current ingest bitrate in kbps.
    pub bitrate_kbps: Option<u32>,
    /// Number of active viewers/readers.
    pub viewers:      Option<u32>,
    /// Path/broadcast name on the media server.
    pub path_name:    String,
}

/// Health summary from the perspective of the provider.
#[derive(Debug, Clone)]
pub struct ProviderHealth {
    pub is_healthy:    bool,
    pub version:       Option<String>,
    pub active_paths:  Option<u32>,
    pub message:       Option<String>,
}

// ── The trait ─────────────────────────────────────────────────────────────────

/// Abstract interface all media providers must implement.
///
/// Implementations live in `providers/mediamtx/` and `providers/antmedia/`.
/// The orchestrator holds an `Arc<dyn MediaProvider + Send + Sync>` per node.
///
/// All methods receive `&self` and are async — implementations are stateless
/// HTTP clients. Node connection details (base URL, token) are baked into the
/// concrete struct at construction time via `ProviderConfig`.
#[async_trait]
pub trait MediaProvider: Send + Sync {
    /// Returns the static capability set for this provider type.
    fn capabilities(&self) -> MediaCapabilities;

    /// Check whether the media node is reachable and healthy.
    async fn health_check(&self) -> Result<ProviderHealth>;

    /// Create a stream path/broadcast slot on the media node.
    /// Idempotent — calling it twice with the same `stream_id` must not error.
    async fn create_stream(&self, cmd: CreateStreamCommand) -> Result<CreatedStream>;

    /// Remove a stream path/broadcast from the media node.
    /// Idempotent — calling it when the stream doesn't exist must not error.
    async fn delete_stream(&self, cmd: DeleteStreamCommand) -> Result<()>;

    /// Query live status for a specific stream.
    async fn get_stream_status(&self, stream_id: Uuid) -> Result<Option<StreamStatus>>;

    /// List all active stream statuses on this node.
    async fn list_active_streams(&self) -> Result<Vec<StreamStatus>>;

    /// Add an RTMP forwarding target to a running stream.
    async fn add_forwarding(&self, cmd: AddForwardingCommand) -> Result<()>;

    /// Remove an RTMP forwarding target from a stream.
    async fn remove_forwarding(&self, cmd: RemoveForwardingCommand) -> Result<()>;
}

// ── Provider configuration ────────────────────────────────────────────────────

/// Connection configuration for a single media node.
/// Passed to provider adapters at construction time.
#[derive(Debug, Clone)]
pub struct ProviderConfig {
    /// HTTP base URL of the media server API.
    /// Example: `http://10.0.0.10:9997` for MediaMTX.
    pub api_base_url: String,

    /// Bearer token for the media server API.
    /// Loaded from the secret store — never from the DB plaintext.
    pub api_token: Option<String>,

    /// Public-facing RTMP ingest hostname/IP (used to build ingest_url).
    /// Example: `10.0.0.10` or `rtmp.cluster.example.com`
    pub rtmp_host: String,

    /// RTMP port. Default: 1935.
    pub rtmp_port: u16,

    /// Public-facing HLS hostname/IP.
    pub hls_host: String,

    /// HLS port. Default: 8888.
    pub hls_port: u16,

    /// SRT ingest port. Default: 8890.
    /// MediaMTX listens on this port for SRT publishers.
    /// The encoder uses: `srt://<rtmp_host>:<srt_port>?streamid=live/<key>`
    pub srt_port: u16,
}

impl ProviderConfig {
    /// Build the full RTMP ingest URL for a given stream key.
    /// Format: `rtmp://<rtmp_host>:<rtmp_port>/live/<stream_key>`
    pub fn rtmp_ingest_url(&self, stream_key: &str) -> String {
        format!("rtmp://{}:{}/live/{}", self.rtmp_host, self.rtmp_port, stream_key)
    }

    /// Build the HLS playback URL for a given stream key.
    ///
    /// BUG-FIX: was `http://host:port/<key>/index.m3u8` — missing `live/` prefix.
    /// MediaMTX serves HLS at `/<path_name>/index.m3u8` where path_name = `live/<key>`.
    /// Correct format: `http://<hls_host>:<hls_port>/live/<stream_key>/index.m3u8`
    pub fn hls_playback_url(&self, stream_key: &str) -> String {
        format!("http://{}:{}/live/{}/index.m3u8", self.hls_host, self.hls_port, stream_key)
    }

    /// Build the SRT ingest URL for a given stream key.
    /// Format: `srt://<rtmp_host>:<srt_port>?streamid=live/<stream_key>`
    pub fn srt_ingest_url(&self, stream_key: &str) -> String {
        format!("srt://{}:{}?streamid=live/{}", self.rtmp_host, self.srt_port, stream_key)
    }
}

// ── Provider registry ─────────────────────────────────────────────────────────

/// Factory: construct the correct `dyn MediaProvider` from a `ProviderType` + config.
/// Called by the orchestrator when a node record is loaded from the database.
pub fn build_provider(
    provider_type: &ProviderType,
    config: ProviderConfig,
) -> std::sync::Arc<dyn MediaProvider> {
    match provider_type {
        ProviderType::MediaMtx =>
            std::sync::Arc::new(crate::media_orchestrator::providers::mediamtx::MediaMtxProvider::new(config)),
        ProviderType::AntMedia =>
            std::sync::Arc::new(crate::media_orchestrator::providers::antmedia::AntMediaProvider::new(config)),
    }
}
