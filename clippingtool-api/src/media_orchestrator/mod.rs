//! Media Orchestrator module.
//!
//! This is the public API surface of the orchestrator.
//! API handlers import `OrchestratorService` and call domain-level methods.
//! They never call provider APIs directly.
//!
//! # Module layout
//!
//! ```
//! media_orchestrator/
//! ├── mod.rs                  ← OrchestratorService + public API (this file)
//! ├── providers/
//! │   ├── mod.rs              ← MediaProvider trait + MediaCapabilities
//! │   ├── mediamtx/mod.rs     ← MediaMTX HTTP adapter
//! │   └── antmedia/mod.rs     ← Ant Media HTTP adapter
//! ├── placement/
//! │   ├── mod.rs
//! │   └── scheduler.rs        ← Node selection algorithm
//! └── reconciliation/
//!     ├── mod.rs
//!     └── reconciler.rs       ← Desired-state drift detection + correction
//! ```

pub mod providers;
pub mod placement;
pub mod reconciliation;

use std::sync::Arc;
use anyhow::{anyhow, Context, Result};
use sqlx::PgPool;
use uuid::Uuid;

use crate::events::{DomainEvent, EventBus};
use providers::{
    build_provider, CreateStreamCommand, DeleteStreamCommand,
    ProviderConfig, ProviderType,
};
use placement::scheduler::{PlacementRequest, select_node, claim_node_slot};

// ── Public command types ──────────────────────────────────────────────────────

/// Input for creating a new stream (channel).
#[derive(Debug)]
pub struct CreateStreamRequest {
    pub stream_id:           Uuid,
    pub organization_id:     Uuid,
    pub name:                String,
    pub stream_key:          String,
    pub preferred_region:    Option<String>,
    pub required_provider:   Option<ProviderType>,
    pub enable_recording:    bool,
    /// Broadcaster's ISO 3166-1 alpha-2 country code (from CF-IPCountry header).
    /// Used for geo proximity scoring in the placement scheduler.
    /// None = neutral geo score (7.5/15 pts).
    pub broadcaster_country: Option<String>,
    /// Broadcaster's coordinates (from IP geolocation, if available).
    /// More precise than country-level scoring.
    pub broadcaster_lat:     Option<f64>,
    pub broadcaster_lon:     Option<f64>,
}

/// Result returned to the API handler after creating a stream.
#[derive(Debug)]
pub struct CreateStreamResult {
    pub node_id:        Uuid,
    pub node_name:      String,
    /// Primary RTMP ingest URL: `rtmp://<host>:1935/live/<stream_key>`
    pub ingest_url:     String,
    /// SRT ingest URL (if supported): `srt://<host>:<srt_port>?streamid=live/<stream_key>`
    pub srt_ingest_url: Option<String>,
    /// HLS playback URL: `http://<host>:8888/live/<stream_key>/index.m3u8`
    pub playback_url:   String,
}

/// Input for deleting a stream from its assigned media node.
#[derive(Debug)]
pub struct DeleteStreamRequest {
    pub stream_id:   Uuid,
    /// Required to build the correct MediaMTX path name (`live/<stream_key>`).
    pub stream_key:  String,
    pub node_id:     Uuid,
}

// ── OrchestratorService ───────────────────────────────────────────────────────

/// The central orchestration service.
///
/// Holds a DB pool and event bus. API handlers receive this via `AppState`.
/// The reconciler also holds a reference.
///
/// All methods are async and stateless — safe to call from multiple Axum workers.
#[derive(Clone)]
pub struct OrchestratorService {
    db:             PgPool,
    event_bus:      Arc<EventBus>,
    /// Bearer token sent to MediaMTX API on every provider call.
    ///
    /// Sourced from `NODE_API_TOKEN` — the same token media node agents use to
    /// authenticate inbound calls to the API. Since all media nodes are provisioned
    /// with the same token, this is the correct shared secret for outbound calls too.
    ///
    /// `None` when `NODE_API_TOKEN` is not set (dev mode only — MediaMTX runs
    /// without API auth in local development).
    node_api_token: Option<String>,
    /// Optional auto-provisioner. Present only when `MEDIA_NODE_PROVISION_ENABLED=true`.
    /// When set, `create_stream` falls back to booting a new Vultr VM if no node has
    /// capacity, then retries placement once the node is active.
    provisioner:    Option<Arc<crate::media_node_provisioner::MediaNodeProvisioner>>,
}

impl std::fmt::Debug for OrchestratorService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrchestratorService").finish_non_exhaustive()
    }
}

impl OrchestratorService {
    pub fn new(db: PgPool, event_bus: Arc<EventBus>, node_api_token: Option<String>) -> Self {
        Self { db, event_bus, node_api_token, provisioner: None }
    }

    /// Attach an auto-provisioner. Called from `main.rs` after the provisioner
    /// is constructed from config.
    pub fn with_provisioner(
        mut self,
        provisioner: crate::media_node_provisioner::MediaNodeProvisioner,
    ) -> Self {
        self.provisioner = Some(Arc::new(provisioner));
        self
    }

    // ── Stream operations ─────────────────────────────────────────────────────

    /// Create a stream on the best available media node.
    ///
    /// Steps:
    /// 1. Run placement scheduler to select a node.
    ///    1a. If no capacity AND provisioner is configured → boot a new node, retry.
    /// 2. Double-check the node still has capacity (optimistic concurrency).
    /// 3. Call the provider to create the stream path.
    /// 4. Persist node assignment + URLs to DB.
    /// 5. Update desired_state = 'live', actual_state = 'provisioning'.
    /// 6. Emit `StreamCreated` domain event.
    pub async fn create_stream(&self, req: CreateStreamRequest) -> Result<CreateStreamResult> {
        // 1. Select node — fall back to provisioning if no capacity
        let placement = PlacementRequest {
            preferred_region:    req.preferred_region.clone(),
            required_provider:   req.required_provider.clone(),
            broadcaster_country: req.broadcaster_country.clone(),
            broadcaster_lat:     req.broadcaster_lat,
            broadcaster_lon:     req.broadcaster_lon,
        };

        let candidate = match select_node(&self.db, &placement).await {
            Ok(node) => node,
            Err(placement_err) => {
                // No capacity — attempt auto-provisioning if enabled.
                match &self.provisioner {
                    None => {
                        return Err(placement_err
                            .context("placement scheduler: no eligible node and auto-provisioning is disabled"));
                    }
                    Some(provisioner) => {
                        tracing::info!(
                            stream_id = %req.stream_id,
                            "orchestrator: no capacity — triggering media node provisioner"
                        );
                        // Boot a new Vultr VM and wait for it to register.
                        // This blocks for up to MEDIA_NODE_BOOT_TIMEOUT_SECS (default 10min).
                        provisioner.provision_and_wait()
                            .await
                            .context("media_node_provisioner: failed to provision new node")?;

                        // Retry placement — the newly active node should now be selected.
                        select_node(&self.db, &placement)
                            .await
                            .context("placement scheduler: no eligible node even after provisioning")?
                    }
                }
            }
        };

        tracing::info!(
            stream_id = %req.stream_id,
            node      = %candidate.name,
            region    = %candidate.region,
            slots     = candidate.available_slots,
            "orchestrator: placing stream on node"
        );

        // 2. Atomically claim one slot on the node using SELECT FOR UPDATE SKIP LOCKED.
        //
        // This replaces the previous optimistic double-check. Under concurrent stream
        // creation, two requests would both pass an optimistic read, both decrement
        // the same last slot, and over-commit the node.
        //
        // `claim_node_slot` opens a transaction, locks the node row, verifies
        // capacity is still available, and increments active_streams atomically.
        // It returns Ok(false) if the node is at capacity (another request won the
        // race) or Ok(true) if the slot was successfully claimed.
        //
        // If false: return an error; the caller can retry placement.
        let slot_claimed = claim_node_slot(&self.db, candidate.id).await
            .context("DB: failed to claim slot on media node")?;

        if !slot_claimed {
            return Err(anyhow!(
                "node {} lost its last slot to a concurrent request — retry placement",
                candidate.name
            ));
        }

        tracing::info!(
            stream_id          = %req.stream_id,
            node               = %candidate.name,
            region             = %candidate.region,
            country            = candidate.country.as_deref().unwrap_or("?"),
            city               = candidate.city.as_deref().unwrap_or("?"),
            processing_region  = candidate.processing_region.as_deref().unwrap_or("default"),
            slots              = candidate.available_slots,
            score              = candidate.placement_score,
            broadcaster_country = req.broadcaster_country.as_deref().unwrap_or("?"),
            "orchestrator: placing stream on node"
        );

        // 3. Call provider
        // IMPORTANT: use candidate.hostname (media_nodes.hostname) — NOT extract_host()
        // on api_base_url. api_base_url is the Docker-internal address (e.g. http://mediamtx:9997)
        // used to call the MediaMTX API from inside the container network.
        // hostname is the PUBLIC-FACING address broadcasters use to push RTMP/SRT
        // (e.g. "localhost" for a local dev setup, or a public IP/domain in production).
        let provider_config = ProviderConfig {
            api_base_url: candidate.api_base_url.clone(),
            api_token:    self.node_api_token.clone(),
            rtmp_host:    candidate.hostname.clone(),
            rtmp_port:    candidate.rtmp_port as u16,
            hls_host:     candidate.hostname.clone(),
            hls_port:     candidate.hls_port as u16,
            srt_port:     candidate.srt_port.unwrap_or(8890) as u16,
        };

        let provider = build_provider(&candidate.provider_type, provider_config);

        let created = provider.create_stream(CreateStreamCommand {
            stream_id:        req.stream_id,
            organization_id:  req.organization_id,
            name:             req.name.clone(),
            stream_key:       req.stream_key.clone(),
            max_bitrate_kbps: None,
            enable_recording: req.enable_recording,
            forward_to:       vec![],
        })
        .await
        .context("provider: failed to create stream path")?;

        // 4. Persist node assignment, lifecycle state, geo data, and placement score to DB.
        // Migration 013 added `srt_ingest_url` column — write it here alongside the
        // RTMP ingest URL so clients can retrieve both after creation.
        sqlx::query!(
            r#"
            UPDATE streams
            SET    active_media_node_id  = $2,
                   desired_state         = 'live',
                   actual_state          = 'provisioning',
                   ingest_url            = $3,
                   playback_url          = $4,
                   srt_ingest_url        = $5,
                   broadcaster_country   = $6,
                   placement_score       = $7::float8,
                   updated_at            = NOW()
            WHERE  id = $1
            "#,
            req.stream_id,
            candidate.id,
            created.rtmp_ingest_url,    // primary ingest URL (RTMP)
            created.hls_playback_url,
            created.srt_ingest_url,     // SRT ingest URL (migration 013 column)
            req.broadcaster_country.as_deref(),
            candidate.placement_score,
        )
        .execute(&self.db)
        .await
        .context("DB: failed to update stream node assignment")?;

        // NOTE: active_streams was already incremented atomically by claim_node_slot above.
        // Do NOT increment again here — that would double-count the slot.

        // 5. Emit event
        let _ = self.event_bus.publish(DomainEvent::StreamCreated {
            stream_id:       req.stream_id,
            organization_id: req.organization_id,
            node_id:         candidate.id,
        });

        tracing::info!(
            stream_id        = %req.stream_id,
            node             = %candidate.name,
            rtmp_ingest_url  = %created.rtmp_ingest_url,
            srt_ingest_url   = %created.srt_ingest_url.as_deref().unwrap_or("none"),
            hls_playback_url = %created.hls_playback_url,
            "orchestrator: stream created"
        );

        Ok(CreateStreamResult {
            node_id:         candidate.id,
            node_name:       candidate.name,
            ingest_url:      created.rtmp_ingest_url.clone(),
            srt_ingest_url:  created.srt_ingest_url,
            playback_url:    created.hls_playback_url,
        })
    }

    /// Mark a stream as desired_state = 'stopped' and remove its path from the node.
    ///
    /// This is the *desired-state write*. The reconciler will also attempt to
    /// clean up on the node if the direct call fails.
    pub async fn delete_stream(&self, req: DeleteStreamRequest) -> Result<()> {
        // Set desired_state = stopped immediately (idempotent, safe)
        sqlx::query!(
            r#"
            UPDATE streams
            SET    desired_state = 'stopped',
                   actual_state  = 'stopping',
                   updated_at    = NOW()
            WHERE  id = $1
            "#,
            req.stream_id,
        )
        .execute(&self.db)
        .await
        .context("DB: failed to set stream desired_state=stopped")?;

        // Best-effort: try to remove path from provider immediately.
        // If this fails, the reconciler will clean up in the next cycle.
        let node_row = sqlx::query!(
            r#"
            SELECT provider, api_base_url, rtmp_port, hls_port, srt_port, hostname, name
            FROM   media_nodes
            WHERE  id = $1
            "#,
            req.node_id,
        )
        .fetch_optional(&self.db)
        .await?;

        if let Some(node) = node_row {
            if let Some(api_url_raw) = node.api_base_url {
                let api_url: String = api_url_raw.to_string();
                let provider_type = match node.provider.as_str() {
                    "antmedia" => ProviderType::AntMedia,
                    _          => ProviderType::MediaMtx,
                };
                // Use hostname (public-facing) not extract_host(api_base_url) (Docker internal)
                let config = ProviderConfig {
                    api_base_url: api_url.clone(),
                    api_token:    self.node_api_token.clone(),
                    rtmp_host:    node.hostname.clone(),
                    rtmp_port:    node.rtmp_port as u16,
                    hls_host:     node.hostname.clone(),
                    hls_port:     node.hls_port as u16,
                    srt_port:     node.srt_port as u16,
                };
                let provider = build_provider(&provider_type, config);

                if let Err(e) = provider.delete_stream(DeleteStreamCommand {
                    stream_id:  req.stream_id,
                    stream_key: req.stream_key.clone(),
                }).await {
                    tracing::warn!(
                        stream_id = %req.stream_id,
                        error     = %e,
                        "orchestrator: direct delete failed — reconciler will retry"
                    );
                    // Do NOT return error — reconciler handles cleanup
                } else {
                    // Direct delete succeeded — mark stopped immediately
                    sqlx::query!(
                        "UPDATE streams SET actual_state = 'stopped', updated_at = NOW()
                         WHERE id = $1",
                        req.stream_id,
                    )
                    .execute(&self.db)
                    .await?;

                    sqlx::query!(
                        "UPDATE media_nodes
                         SET active_streams = GREATEST(0, active_streams - 1), updated_at = NOW()
                         WHERE id = $1",
                        req.node_id,
                    )
                    .execute(&self.db)
                    .await?;
                }
            }
        }

        Ok(())
    }

    // ── Health check for a node ───────────────────────────────────────────────

    /// Run a health check against a media node and update its state.
    /// Called by the heartbeat endpoint after the node reports in.
    pub async fn check_node_health(&self, node_id: Uuid) -> Result<bool> {
        let node_row = sqlx::query!(
            "SELECT provider, api_base_url, rtmp_port, hls_port, srt_port, hostname, name
             FROM   media_nodes WHERE id = $1",
            node_id,
        )
        .fetch_optional(&self.db)
        .await?;

        let node = match node_row {
            Some(n) => n,
            None    => return Ok(false),
        };

        let api_url: String = match node.api_base_url {
            Some(u) => u.to_string(),
            None    => return Ok(false), // Node not yet configured
        };

        let provider_type = match node.provider.as_str() {
            "antmedia" => ProviderType::AntMedia,
            _          => ProviderType::MediaMtx,
        };
        // Use hostname (public-facing) for URL building, NOT extract_host(api_base_url)
        let config = ProviderConfig {
            api_base_url: api_url.clone(),
            api_token:    self.node_api_token.clone(),
            rtmp_host:    node.hostname.clone(),
            rtmp_port:    node.rtmp_port as u16,
            hls_host:     node.hostname.clone(),
            hls_port:     node.hls_port as u16,
            srt_port:     node.srt_port as u16,
        };
        let provider = build_provider(&provider_type, config);

        match provider.health_check().await {
            Ok(health) => {
                if !health.is_healthy {
                    tracing::warn!(
                        node_id = %node_id,
                        message = health.message.as_deref().unwrap_or("unknown"),
                        "orchestrator: node health check failed"
                    );
                    // Mark node offline if health check fails
                    sqlx::query!(
                        "UPDATE media_nodes SET state = 'offline', updated_at = NOW() WHERE id = $1",
                        node_id,
                    )
                    .execute(&self.db)
                    .await?;
                }
                Ok(health.is_healthy)
            }
            Err(e) => {
                tracing::warn!(node_id = %node_id, error = %e, "orchestrator: health check error");
                Ok(false)
            }
        }
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Extract the hostname from an HTTP URL.
/// `http://10.0.0.10:9997` → `10.0.0.10`
pub(crate) fn extract_host(url: &str) -> String {
    url.trim_start_matches("http://")
        .trim_start_matches("https://")
        .split(':')
        .next()
        .unwrap_or("127.0.0.1")
        .to_string()
}
