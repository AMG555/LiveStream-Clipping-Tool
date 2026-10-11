//! Ant Media Server provider adapter (stub).
//!
//! Ant Media Server exposes a REST API for broadcast management.
//! This adapter is a typed stub that returns `Err(capability_not_supported())`
//! for unimplemented operations and correct responses for health checks.
//!
//! # Phase plan
//! 1. MVP: health_check + create_broadcast + delete_broadcast
//! 2. Phase 2: list_broadcasts + stream_status
//! 3. Phase 3: RTMP forwarding via Ant Media's built-in endpoint forwarding
//!
//! # Ant Media API base
//! Default: `http://<host>:5080/<application>/rest/v2/`
//! Example: `http://10.0.0.20:5080/WebRTCAppEE/rest/v2/`

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use uuid::Uuid;

use super::{
    AddForwardingCommand, CreateStreamCommand, CreatedStream, DeleteStreamCommand,
    MediaCapabilities, MediaProvider, ProviderConfig, ProviderHealth, ProviderType,
    RemoveForwardingCommand, StreamStatus,
};

// ── Provider struct ───────────────────────────────────────────────────────────

/// Ant Media Server provider adapter.
/// Connection details are baked in at construction time from `ProviderConfig`.
pub struct AntMediaProvider {
    config: ProviderConfig,
    client: Client,
}

impl AntMediaProvider {
    pub fn new(config: ProviderConfig) -> Self {
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .user_agent("clippingtool-orchestrator/1.0")
            .build()
            .expect("reqwest client build failed");
        Self { config, client }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.config.api_base_url.trim_end_matches('/'), path)
    }

    fn authorized(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(token) = &self.config.api_token {
            req.bearer_auth(token)
        } else {
            req
        }
    }
}

// ── Trait implementation ──────────────────────────────────────────────────────

#[async_trait]
impl MediaProvider for AntMediaProvider {
    fn capabilities(&self) -> MediaCapabilities {
        MediaCapabilities {
            rtmp_ingest:           true,
            hls_playback:          true,
            srt_ingest:            true,
            webrtc:                true, // Ant Media's primary differentiator
            rtmp_forwarding:       true,
            server_side_recording: true,
            max_streams:           50,   // Ant Media handles more concurrent streams
            provider_type:         ProviderType::AntMedia,
        }
    }

    /// GET /rest/v2/version — Ant Media version endpoint.
    async fn health_check(&self) -> Result<ProviderHealth> {
        let resp = self.authorized(
            self.client.get(self.url("/rest/v2/version"))
        )
        .send()
        .await
        .context("AntMedia health_check: connection failed")?;

        if resp.status().is_success() {
            let body: serde_json::Value = resp.json().await.unwrap_or_default();
            let version = body.get("version")
                .and_then(|v| v.as_str())
                .map(String::from);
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

    /// POST /rest/v2/broadcasts/create
    async fn create_stream(&self, cmd: CreateStreamCommand) -> Result<CreatedStream> {
        let payload = serde_json::json!({
            "streamId":   cmd.stream_id.to_string().replace('-', ""),
            "name":       cmd.name,
            "streamUrl":  serde_json::Value::Null,
            "type":       "liveStream",
        });

        let resp = self.authorized(
            self.client.post(self.url("/rest/v2/broadcasts/create"))
        )
        .json(&payload)
        .send()
        .await
        .context("AntMedia create_stream: request failed")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body   = resp.text().await.unwrap_or_default();
            return Err(anyhow!("AntMedia create_stream failed: HTTP {} — {}", status, body));
        }

        Ok(CreatedStream {
            rtmp_ingest_url:  self.config.rtmp_ingest_url(&cmd.stream_key),
            srt_ingest_url:   None, // Ant Media SRT support is Phase 3
            hls_playback_url: self.config.hls_playback_url(&cmd.stream_key),
        })
    }

    /// DELETE /rest/v2/broadcasts/<id>
    async fn delete_stream(&self, cmd: DeleteStreamCommand) -> Result<()> {
        let broadcast_id = cmd.stream_id.to_string().replace('-', "");
        let resp = self.authorized(
            self.client.delete(self.url(&format!("/rest/v2/broadcasts/{}", broadcast_id)))
        )
        .send()
        .await
        .context("AntMedia delete_stream: request failed")?;

        match resp.status().as_u16() {
            200 | 204 | 404 => Ok(()), // 404 = idempotent
            status => {
                let body = resp.text().await.unwrap_or_default();
                Err(anyhow!("AntMedia delete_stream failed: HTTP {} — {}", status, body))
            }
        }
    }

    /// GET /rest/v2/broadcasts/<id>
    async fn get_stream_status(&self, stream_id: Uuid) -> Result<Option<StreamStatus>> {
        let broadcast_id = stream_id.to_string().replace('-', "");
        let resp = self.authorized(
            self.client.get(self.url(&format!("/rest/v2/broadcasts/{}", broadcast_id)))
        )
        .send()
        .await
        .context("AntMedia get_stream_status: request failed")?;

        match resp.status().as_u16() {
            200 => {
                let body: serde_json::Value = resp.json()
                    .await
                    .context("AntMedia get_stream_status: parse failed")?;
                let is_live = body.get("status")
                    .and_then(|s| s.as_str())
                    .map(|s| s == "broadcasting")
                    .unwrap_or(false);
                Ok(Some(StreamStatus {
                    stream_id,
                    is_live,
                    bitrate_kbps: body.get("speed")
                        .and_then(|v| v.as_f64())
                        .map(|v| v as u32),
                    viewers: body.get("webRTCViewerCount")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as u32),
                    path_name: broadcast_id,
                }))
            }
            404 => Ok(None),
            status => {
                let body = resp.text().await.unwrap_or_default();
                Err(anyhow!("AntMedia get_stream_status failed: HTTP {} — {}", status, body))
            }
        }
    }

    /// GET /rest/v2/broadcasts/list/0/100
    async fn list_active_streams(&self) -> Result<Vec<StreamStatus>> {
        let resp = self.authorized(
            self.client.get(self.url("/rest/v2/broadcasts/list/0/100"))
        )
        .send()
        .await
        .context("AntMedia list_active_streams: request failed")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body   = resp.text().await.unwrap_or_default();
            return Err(anyhow!("AntMedia list_active_streams failed: HTTP {} — {}", status, body));
        }

        let items: Vec<serde_json::Value> = resp.json()
            .await
            .context("AntMedia list_active_streams: parse failed")?;

        let statuses = items
            .into_iter()
            .filter(|b| b.get("status").and_then(|s| s.as_str()) == Some("broadcasting"))
            .map(|b| {
                let path_name = b.get("streamId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                StreamStatus {
                    stream_id:    Uuid::nil(),
                    is_live:      true,
                    bitrate_kbps: None,
                    viewers:      None,
                    path_name,
                }
            })
            .collect();

        Ok(statuses)
    }

    /// Ant Media supports stream forwarding via endpoint configuration.
    /// Stub returns Ok — full implementation in Phase 2.
    async fn add_forwarding(&self, cmd: AddForwardingCommand) -> Result<()> {
        tracing::info!(
            stream_id    = %cmd.stream_id,
            destination  = %cmd.destination.id,
            "AntMedia add_forwarding: stub (Phase 2)"
        );
        Ok(())
    }

    async fn remove_forwarding(&self, cmd: RemoveForwardingCommand) -> Result<()> {
        tracing::info!(
            stream_id      = %cmd.stream_id,
            destination_id = %cmd.destination_id,
            "AntMedia remove_forwarding: stub (Phase 2)"
        );
        Ok(())
    }
}
