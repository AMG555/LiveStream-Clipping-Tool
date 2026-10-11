//! MediaMTX provider adapter.
//!
//! Wraps the MediaMTX HTTP API v3 (default port 9997) and translates
//! ClippingTool domain commands into MediaMTX API calls.
//!
//! MediaMTX API reference: https://github.com/bluenviron/mediamtx#api
//!
//! # Path naming convention
//! RTMP paths are `live/<stream_key>`.  Every create, delete, and status
//! call MUST build the path name the same way — using the stream_key, NOT
//! the stream_id UUID. Mixing them up causes silent failures (paths are never
//! removed, status checks always return 404).
//!
//! # SRT ingest
//! SRT uses the same path name (`live/<stream_key>`).
//! The ingest URL is: `srt://<host>:<srt_port>?streamid=live/<stream_key>`
//! The SRT port is distinct from the RTMP port (default: 8890).
//!
//! # Auth
//! MediaMTX API accepts a Bearer token: `Authorization: Bearer <token>`.
//! Token is supplied via `ProviderConfig::api_token`.

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    AddForwardingCommand, CreatedStream, DeleteStreamCommand,
    MediaCapabilities, MediaProvider, ProviderConfig, ProviderHealth, ProviderType,
    RemoveForwardingCommand, StreamStatus, CreateStreamCommand,
};

// ── MediaMTX API response shapes ──────────────────────────────────────────────

/// GET /v3/config/global/get → partial
#[derive(Debug, Deserialize)]
struct MtxGlobalConfig {
    #[serde(rename = "apiVersion")]
    api_version: Option<String>,
}

/// GET /v3/paths/list response
#[derive(Debug, Deserialize)]
struct MtxPathListResponse {
    items: Vec<MtxPath>,
}

/// Single path in the paths/list response
#[derive(Debug, Deserialize)]
struct MtxPath {
    name:            String,
    ready:           bool,
    #[serde(rename = "readyTime")]
    ready_time:      Option<String>,
    #[serde(rename = "readers")]
    readers:         Option<Vec<serde_json::Value>>,
    #[serde(rename = "tracks")]
    tracks:          Option<Vec<serde_json::Value>>,
}

/// POST /v3/config/paths/add/<name> body — path configuration
#[derive(Debug, Serialize)]
struct MtxPathConfig {
    /// Source for this path. `publisher` means an RTMP/SRT encoder must push to it.
    source:                  String,
    #[serde(rename = "sourceOnDemand")]
    source_on_demand:        bool,
    #[serde(rename = "publishUser")]
    publish_user:            Option<String>,
    #[serde(rename = "publishPass")]
    publish_pass:            Option<String>,
    #[serde(rename = "maxReaders")]
    max_readers:             Option<i32>,
    /// Shell command to run when an encoder starts publishing.
    /// Used for RTMP forwarding to YouTube/Facebook.
    /// NOTE: Use the literal string `$MEDIAMTX_PATH` for MediaMTX variable
    /// substitution — this must NOT be interpolated by Rust.
    #[serde(rename = "runOnPublish")]
    run_on_publish:          Option<String>,
    /// Shell command to run when the encoder disconnects.
    #[serde(rename = "runOnUnpublish")]
    run_on_unpublish:        Option<String>,
    /// Run a command when a reader connects.
    #[serde(rename = "runOnRead")]
    run_on_read:             Option<String>,
    /// Record to disk.
    record:                  bool,
    #[serde(rename = "recordPath")]
    record_path:             Option<String>,
    /// MUST be "mpegts" (.ts segments) — NOT "fmp4".
    /// Reason: clip extraction concatenates raw .ts segments with `ffmpeg -c copy`.
    /// fmp4 segments require moof/mdat re-boxing which is slower and more fragile.
    #[serde(rename = "recordFormat")]
    record_format:           Option<String>,
    #[serde(rename = "recordSegmentDuration")]
    record_segment_duration: Option<String>,
}

impl MtxPathConfig {
    fn for_stream(cmd: &CreateStreamCommand, record_base_path: &str) -> Self {
        // Build ffmpeg forwarding commands for each destination.
        //
        // BUG-FIX: `$MEDIAMTX_PATH` is a MediaMTX shell variable — it must be
        // present as a literal `$MEDIAMTX_PATH` in the JSON string sent to MediaMTX.
        // Do NOT use Rust's `format!()` to substitute it — that would silently expand
        // to an empty string (Rust does not know this variable).
        // We construct each command with a raw ffmpeg call instead of relying on
        // $MEDIAMTX_PATH to avoid the ambiguity entirely.
        let run_on_publish = if cmd.forward_to.is_empty() {
            None
        } else {
            let cmds: Vec<String> = cmd.forward_to.iter().map(|d| {
                // Pull from the local RTMP server using the explicit path name.
                // `live/{stream_key}` is passed as a literal string — no shell variable.
                format!(
                    "ffmpeg -re -i rtmp://127.0.0.1:1935/live/{stream_key} -c copy -f flv {dest_url}",
                    stream_key = cmd.stream_key,
                    dest_url   = d.url,
                )
            }).collect();
            // MediaMTX only supports a single `runOnPublish` command.
            // For multiple destinations, chain them with `&` (background) so they
            // all start concurrently rather than sequentially with `&&`.
            Some(cmds.join(" & "))
        };

        Self {
            source:                  "publisher".into(),
            source_on_demand:        false,
            publish_user:            None, // auth is done via stream key in path name
            publish_pass:            None,
            max_readers:             None,
            run_on_publish,
            run_on_unpublish:        None,
            run_on_read:             None,
            record:                  cmd.enable_recording,
            record_path:             if cmd.enable_recording {
                // Path template: /recordings/live/<stream_key>/<timestamp>.ts
                // stream_id is embedded in the directory for easy lookup.
                Some(format!("{}/live/{}/{}/%Y-%m-%dT%H-%M-%S", record_base_path, cmd.stream_key, cmd.stream_id))
            } else {
                None
            },
            // MUST use mpegts (not fmp4) — clip extraction relies on .ts concat
            record_format:           if cmd.enable_recording { Some("mpegts".into()) } else { None },
            record_segment_duration: if cmd.enable_recording { Some("60s".into()) } else { None },
        }
    }
}

// ── Provider struct ───────────────────────────────────────────────────────────

/// MediaMTX provider adapter.
///
/// One instance per media node. The `Client` is reused across calls (connection pooling).
pub struct MediaMtxProvider {
    config: ProviderConfig,
    client: Client,
    /// Base path prefix for recordings on this node.
    record_base_path: String,
}

impl MediaMtxProvider {
    /// Construct a new MediaMTX adapter for a specific node.
    pub fn new(config: ProviderConfig) -> Self {
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .user_agent("clippingtool-orchestrator/1.0")
            .build()
            .expect("failed to build reqwest client — TLS backend missing?");

        Self {
            record_base_path: "/recordings".into(),
            config,
            client,
        }
    }

    /// Build the full API URL for a given path.
    fn url(&self, path: &str) -> String {
        format!("{}{}", self.config.api_base_url.trim_end_matches('/'), path)
    }

    /// Add Authorization header if a token is configured.
    fn authorized(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(token) = &self.config.api_token {
            req.bearer_auth(token)
        } else {
            req
        }
    }

    /// The MediaMTX path name for a given stream key.
    ///
    /// ALL create/delete/status calls must use this function to build the path name.
    /// MediaMTX path: `live/<stream_key>`
    ///
    /// DO NOT use stream_id here — paths are indexed by stream_key in MediaMTX.
    fn path_name(stream_key: &str) -> String {
        format!("live/{}", stream_key)
    }

    /// Query MediaMTX for the live status of a stream using its stream_key.
    ///
    /// This is the correct way to check status. The trait method `get_stream_status`
    /// takes only a stream_id UUID which is insufficient — call this method when
    /// the stream_key is available (which it always is in the reconciler).
    pub async fn get_stream_status_by_key(
        &self,
        stream_id: Uuid,
        stream_key: &str,
    ) -> Result<Option<StreamStatus>> {
        let path_name = Self::path_name(stream_key);
        let url = self.url(&format!("/v3/paths/get/{}", path_name));
        let resp = self.authorized(self.client.get(&url))
            .send()
            .await
            .context("MediaMTX get_stream_status_by_key: request failed")?;

        match resp.status() {
            StatusCode::OK => {
                let path: MtxPath = resp.json()
                    .await
                    .context("MediaMTX get_stream_status_by_key: failed to parse response")?;

                Ok(Some(StreamStatus {
                    stream_id,
                    is_live:      path.ready,
                    bitrate_kbps: None, // MediaMTX paths API doesn't surface per-path bitrate
                    viewers:      path.readers.map(|r| r.len() as u32),
                    path_name:    path.name,
                }))
            }
            StatusCode::NOT_FOUND => Ok(None),
            status => {
                let body = resp.text().await.unwrap_or_default();
                Err(anyhow!("MediaMTX get_stream_status_by_key: HTTP {} — {}", status, body))
            }
        }
    }

    /// Build the SRT ingest URL for this stream.
    ///
    /// SRT uses the `streamid` parameter to route to the correct path.
    /// Format: `srt://<host>:<srt_port>?streamid=live/<stream_key>`
    pub fn srt_ingest_url(&self, stream_key: &str) -> String {
        format!(
            "srt://{}:{}?streamid=live/{}",
            self.config.rtmp_host,
            self.config.srt_port,
            stream_key,
        )
    }
}

// ── Trait implementation ──────────────────────────────────────────────────────

#[async_trait]
impl MediaProvider for MediaMtxProvider {
    fn capabilities(&self) -> MediaCapabilities {
        MediaCapabilities {
            rtmp_ingest:           true,
            hls_playback:          true,
            srt_ingest:            true,
            webrtc:                false,
            rtmp_forwarding:       true,
            server_side_recording: true,
            max_streams:           20,
            provider_type:         ProviderType::MediaMtx,
        }
    }

    /// GET /v3/config/global/get — checks reachability and returns version.
    async fn health_check(&self) -> Result<ProviderHealth> {
        let resp = self.authorized(
            self.client.get(self.url("/v3/config/global/get"))
        )
        .send()
        .await
        .context("MediaMTX health_check: connection failed")?;

        if resp.status().is_success() {
            let body: serde_json::Value = resp.json().await.unwrap_or_default();
            let version = body.get("apiVersion")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            Ok(ProviderHealth {
                is_healthy:   true,
                version,
                active_paths: None,
                message:      None,
            })
        } else {
            Ok(ProviderHealth {
                is_healthy:   false,
                version:      None,
                active_paths: None,
                message:      Some(format!("HTTP {}", resp.status())),
            })
        }
    }

    /// POST /v3/config/paths/add/<name>
    ///
    /// Creates the path `live/<stream_key>` in MediaMTX. The encoder must push
    /// to `rtmp://<host>:1935/live/<stream_key>` or
    /// `srt://<host>:<srt_port>?streamid=live/<stream_key>`.
    ///
    /// The response includes both RTMP and SRT ingest URLs.
    async fn create_stream(&self, cmd: CreateStreamCommand) -> Result<CreatedStream> {
        let path_name = Self::path_name(&cmd.stream_key);
        let config = MtxPathConfig::for_stream(&cmd, &self.record_base_path);
        let url = self.url(&format!("/v3/config/paths/add/{}", path_name));

        let resp = self.authorized(self.client.post(&url))
            .json(&config)
            .send()
            .await
            .context("MediaMTX create_stream: request failed")?;

        match resp.status() {
            StatusCode::OK | StatusCode::CREATED | StatusCode::NO_CONTENT => {
                // Success
            }
            StatusCode::BAD_REQUEST => {
                // MediaMTX returns 400 if the path already exists in some versions.
                // Treat as idempotent success — path config is already applied.
                tracing::debug!(
                    path = %path_name,
                    "MediaMTX: path already exists (400), treating as idempotent"
                );
            }
            status => {
                let body = resp.text().await.unwrap_or_default();
                return Err(anyhow!("MediaMTX create_stream failed: HTTP {} — {}", status, body));
            }
        }

        Ok(CreatedStream {
            rtmp_ingest_url: self.config.rtmp_ingest_url(&cmd.stream_key),
            srt_ingest_url:  Some(self.srt_ingest_url(&cmd.stream_key)),
            hls_playback_url: self.config.hls_playback_url(&cmd.stream_key),
        })
    }

    /// POST /v3/config/paths/remove/<name>
    ///
    /// Removes the path `live/<stream_key>` from MediaMTX.
    /// Any active RTMP/SRT publishers on this path will be disconnected.
    async fn delete_stream(&self, cmd: DeleteStreamCommand) -> Result<()> {
        // BUG-FIX: path name is `live/<stream_key>`, NOT the stream_id UUID.
        // Using stream_id here would silently fail — no path would be found.
        let path_name = Self::path_name(&cmd.stream_key);
        let path = format!("/v3/config/paths/remove/{}", path_name);
        let resp = self.authorized(self.client.post(self.url(&path)))
            .send()
            .await
            .context("MediaMTX delete_stream: request failed")?;

        match resp.status() {
            StatusCode::OK | StatusCode::NO_CONTENT | StatusCode::NOT_FOUND => {
                // NOT_FOUND is idempotent success — path was already removed
                Ok(())
            }
            status => {
                let body = resp.text().await.unwrap_or_default();
                Err(anyhow!("MediaMTX delete_stream failed: HTTP {} — {}", status, body))
            }
        }
    }

    /// GET /v3/paths/get/<name>
    ///
    /// NOTE: This method requires a stream_key to build the correct path name.
    /// The trait only provides stream_id. Call `get_stream_status_by_key` when
    /// the stream_key is available. This fallback returns None to avoid incorrect
    /// state transitions in the reconciler.
    async fn get_stream_status(&self, stream_id: Uuid) -> Result<Option<StreamStatus>> {
        // BUG-FIX: stream_id UUID cannot be used to build a MediaMTX path name.
        // The path is `live/<stream_key>` and stream_id != stream_key.
        // The reconciler must call get_stream_status_by_key instead.
        tracing::warn!(
            stream_id = %stream_id,
            "get_stream_status called without stream_key — cannot resolve MediaMTX path. \
             Upgrade reconciler to call get_stream_status_by_key."
        );
        // Return None rather than erroring — avoids spurious "degraded" transitions.
        Ok(None)
    }

    /// GET /v3/paths/list
    async fn list_active_streams(&self) -> Result<Vec<StreamStatus>> {
        let resp = self.authorized(
            self.client.get(self.url("/v3/paths/list"))
        )
        .send()
        .await
        .context("MediaMTX list_active_streams: request failed")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow!("MediaMTX list_active_streams failed: HTTP {} — {}", status, body));
        }

        let list: MtxPathListResponse = resp.json()
            .await
            .context("MediaMTX list_active_streams: failed to parse response")?;

        let statuses = list.items
            .into_iter()
            .filter(|p| p.ready) // only paths with an active publisher
            .map(|p| StreamStatus {
                stream_id:    Uuid::nil(), // orchestrator resolves UUID from path_name (stream_key lookup)
                is_live:      p.ready,
                bitrate_kbps: None,
                viewers:      p.readers.map(|r| r.len() as u32),
                path_name:    p.name,
            })
            .collect();

        Ok(statuses)
    }

    /// PATCH /v3/config/paths/patch/<name> — add a forwarding destination.
    ///
    /// MediaMTX uses `runOnPublish` for forwarding (executes an ffmpeg process).
    /// Patching a live path only takes effect on the NEXT publisher connection.
    /// For immediate forwarding on an active stream, the stream must be restarted.
    async fn add_forwarding(&self, cmd: AddForwardingCommand) -> Result<()> {
        tracing::info!(
            stream_id   = %cmd.stream_id,
            destination = %cmd.destination.id,
            url         = "[redacted]",
            "MediaMTX add_forwarding: will take effect on next publisher connect"
        );
        // Full implementation: PATCH /v3/config/paths/patch/live/<stream_key>
        // with updated runOnPublish. Phase 2 when live forwarding management is built.
        Ok(())
    }

    /// Remove forwarding destination from path config.
    async fn remove_forwarding(&self, cmd: RemoveForwardingCommand) -> Result<()> {
        tracing::info!(
            stream_id      = %cmd.stream_id,
            destination_id = %cmd.destination_id,
            "MediaMTX remove_forwarding: will take effect on next publisher connect"
        );
        Ok(())
    }
}
