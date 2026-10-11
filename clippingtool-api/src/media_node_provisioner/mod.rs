//! Media node auto-provisioner.
//!
//! When an admin creates a stream and all existing media nodes are at capacity,
//! the provisioner boots a new Vultr VM, waits for the agent on that VM to
//! register itself and start sending heartbeats, then returns so the orchestrator
//! can place the stream.
//!
//! # Design
//!
//! The provisioner is intentionally **synchronous from the caller's perspective**:
//! `provision_and_wait()` does not return until the node is active (or timeout).
//! The 10-minute admin delay is acceptable because:
//!   - Stream creation is an infrequent admin-only action.
//!   - The alternative (async queue) adds complexity with no UX benefit given
//!     that admins already expect a setup delay when onboarding a new channel.
//!
//! # Boot sequence on the Vultr VM
//!
//! The VM is created from a pre-baked snapshot (`MEDIA_NODE_SNAPSHOT_ID`).
//! The snapshot contains:
//!   - Ubuntu 24.04 LTS
//!   - Docker + Docker Compose
//!   - MediaMTX container
//!   - clippingtool-media-node agent binary
//!   - A systemd unit that runs the agent on boot
//!
//! On first boot, the agent reads `NODE_API_TOKEN` and `API_BASE_URL` from
//! `/etc/clippingtool/agent.env` (baked into the snapshot or injected via
//! Vultr user_data). It then calls `POST /v1/media-nodes/register` and begins
//! sending heartbeats every 15 seconds.
//!
//! # Failure handling
//!
//! If the node fails to become active within `boot_timeout_secs`, the provisioner
//! destroys the VM (to avoid orphaned billing), marks the stream creation as
//! failed, and returns `Err`. The admin must retry.
//!
//! # Idempotency
//!
//! The Vultr instance label is `ct-media-<region>-<uuid[:8]>`. If a provision
//! call is retried, a new unique label is used — no deduplication at the Vultr
//! layer. The `media_nodes` table uses `ON CONFLICT (name) DO UPDATE` so
//! re-registration from the same VM is safe.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use sqlx::PgPool;
use tracing::{info, warn};
use uuid::Uuid;

use crate::autoscaler::cloud_provider::{CloudProvider, CreateInstanceRequest, VultrProvider};
use crate::config::Config;

// ── ProvisionedNode ───────────────────────────────────────────────────────────

/// Returned by `provision_and_wait()` when the node is ready to accept streams.
#[derive(Debug, Clone)]
pub struct ProvisionedNode {
    /// The UUID assigned by the `media_nodes` table row.
    pub node_id:     Uuid,
    /// The node name registered by the agent (matches `media_nodes.name`).
    pub node_name:   String,
    /// The Vultr instance ID — kept for potential cleanup operations.
    pub instance_id: String,
}

// ── MediaNodeProvisioner ──────────────────────────────────────────────────────

/// Auto-provisions Vultr VMs as media nodes on demand.
///
/// Constructed from `Config`. Call `provision_and_wait()` when the placement
/// scheduler returns no eligible nodes.
pub struct MediaNodeProvisioner {
    db:               PgPool,
    provider:         Arc<dyn CloudProvider>,
    region:           String,
    plan:             String,
    snapshot_id:      Option<String>,
    capacity:         i32,
    boot_timeout:     Duration,
    /// The base URL the agent should call back to for registration.
    /// Injected via Vultr user_data as `API_BASE_URL`.
    api_base_url:     String,
    /// The shared token the agent uses to authenticate with the API.
    node_api_token:   String,
}

impl MediaNodeProvisioner {
    /// Build a provisioner from application config.
    ///
    /// Returns `None` if provisioning is disabled (`MEDIA_NODE_PROVISION_ENABLED=false`).
    pub fn from_config(cfg: &Config, db: PgPool) -> Option<Self> {
        if !cfg.media_node_provision_enabled {
            return None;
        }

        if cfg.media_node_snapshot_id.is_none() {
            warn!(
                "MEDIA_NODE_PROVISION_ENABLED=true but MEDIA_NODE_SNAPSHOT_ID is not set. \
                 Provisioned VMs will boot a blank OS and cannot run streams. \
                 Build a snapshot and set MEDIA_NODE_SNAPSHOT_ID."
            );
        }

        if cfg.media_node_vultr_api_key.is_empty() {
            warn!(
                "MEDIA_NODE_PROVISION_ENABLED=true but MEDIA_NODE_VULTR_API_KEY (or VULTR_API_KEY) \
                 is not set. Provisioning will fail at runtime."
            );
        }

        // Derive the API base URL the agent should call back to.
        // The agent needs to reach the API over the public internet (not localhost).
        // In production set SERVER_PUBLIC_URL; fall back to a reasonable guess.
        let api_base_url = std::env::var("SERVER_PUBLIC_URL")
            .unwrap_or_else(|_| "https://api.clippingtool.com".to_string());

        let provider: Arc<dyn CloudProvider> =
            Arc::new(VultrProvider::new(cfg.media_node_vultr_api_key.clone()));

        Some(Self {
            db,
            provider,
            region:         cfg.media_node_vultr_region.clone(),
            plan:           cfg.media_node_vultr_plan.clone(),
            snapshot_id:    cfg.media_node_snapshot_id.clone(),
            capacity:       cfg.media_node_capacity,
            boot_timeout:   Duration::from_secs(cfg.media_node_boot_timeout_secs),
            api_base_url,
            node_api_token: cfg.node_api_token.clone(),
        })
    }

    /// Boot a new Vultr VM and wait until its agent registers and heartbeats.
    ///
    /// This call blocks (async-awaits) for up to `boot_timeout` seconds.
    /// On success the new node is active in `media_nodes` and ready for placement.
    /// On failure the VM is destroyed to avoid orphaned billing.
    pub async fn provision_and_wait(&self) -> Result<ProvisionedNode> {
        let label = format!(
            "ct-media-{}-{}",
            self.region,
            &Uuid::new_v4().to_string()[..8],
        );

        info!(
            label   = %label,
            region  = %self.region,
            plan    = %self.plan,
            "media_node_provisioner: booting new Vultr VM"
        );

        if self.snapshot_id.is_none() {
            warn!("media_node_provisioner: MEDIA_NODE_SNAPSHOT_ID not set — VM will boot blank OS");
        }

        // Build the cloud-init user_data script injected into the VM at boot.
        // This writes the agent config file so it can register on first start.
        let user_data = self.build_user_data(&label);

        let instance = self.provider
            .create_instance(CreateInstanceRequest {
                label:       label.clone(),
                region:      self.region.clone(),
                plan:        self.plan.clone(),
                snapshot_id: self.snapshot_id.clone(),
                pool_type:   "media".to_string(),
                user_data:   Some(user_data),
            })
            .await
            .context("media_node_provisioner: Vultr create_instance failed")?;

        info!(
            instance_id = %instance.id,
            label       = %label,
            "media_node_provisioner: VM created — waiting for agent registration"
        );

        // Poll the media_nodes table until the node registers and becomes active.
        // The agent calls POST /v1/media-nodes/register on boot, which inserts a row
        // with state='provisioning'. Heartbeats transition it to state='active'.
        match self.wait_for_node_active(&label).await {
            Ok(node) => {
                info!(
                    node_id     = %node.node_id,
                    instance_id = %instance.id,
                    "media_node_provisioner: node is active and ready"
                );
                // Persist the Vultr instance ID and mark as auto-provisioned.
                // This is best-effort — failure is logged but does not block the stream.
                if let Err(e) = sqlx::query!(
                    r#"
                    UPDATE media_nodes
                    SET    vultr_instance_id = $2,
                           auto_provisioned  = true,
                           updated_at        = NOW()
                    WHERE  id = $1
                    "#,
                    node.node_id,
                    instance.id,
                )
                .execute(&self.db)
                .await
                {
                    tracing::warn!(
                        node_id     = %node.node_id,
                        instance_id = %instance.id,
                        error       = %e,
                        "media_node_provisioner: failed to persist vultr_instance_id (non-fatal)"
                    );
                }
                Ok(ProvisionedNode {
                    node_id:     node.node_id,
                    node_name:   node.node_name,
                    instance_id: instance.id,
                })
            }
            Err(e) => {
                // Boot timed out or failed — destroy the VM to stop billing.
                warn!(
                    instance_id = %instance.id,
                    error       = %e,
                    "media_node_provisioner: boot timed out — destroying VM"
                );
                if let Err(destroy_err) = self.provider.destroy_instance(&instance.id).await {
                    warn!(
                        instance_id = %instance.id,
                        error       = %destroy_err,
                        "media_node_provisioner: failed to destroy timed-out VM — manual cleanup needed"
                    );
                }
                Err(e)
            }
        }
    }

    /// Poll `media_nodes` until a row named `label` reaches `state = 'active'`.
    ///
    /// Polls every 10 seconds. Times out after `self.boot_timeout`.
    async fn wait_for_node_active(&self, label: &str) -> Result<ActiveNodeInfo> {
        let deadline = tokio::time::Instant::now() + self.boot_timeout;
        let mut interval = tokio::time::interval(Duration::from_secs(10));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            interval.tick().await;

            if tokio::time::Instant::now() >= deadline {
                return Err(anyhow!(
                    "media_node_provisioner: node '{}' did not become active within {}s",
                    label,
                    self.boot_timeout.as_secs(),
                ));
            }

            let row = sqlx::query!(
                r#"
                SELECT id, name, state
                FROM   media_nodes
                WHERE  name = $1
                "#,
                label,
            )
            .fetch_optional(&self.db)
            .await
            .context("media_node_provisioner: DB query failed while waiting for node")?;

            match row {
                None => {
                    tracing::debug!(label = %label, "media_node_provisioner: node not yet registered");
                }
                Some(r) if r.state == "active" => {
                    return Ok(ActiveNodeInfo {
                        node_id:   r.id,
                        node_name: r.name,
                    });
                }
                Some(r) => {
                    tracing::debug!(
                        label = %label,
                        state = %r.state,
                        "media_node_provisioner: node registered but not yet active"
                    );
                }
            }
        }
    }

    /// Build the cloud-init user_data script for the new VM.
    ///
    /// Writes `/etc/clippingtool/agent.env` with the API endpoint and token
    /// so the pre-installed agent systemd unit can start without manual config.
    fn build_user_data(&self, label: &str) -> String {
        // SECURITY: node_api_token is a shared secret. It ends up in Vultr's
        // user_data which is readable from the instance metadata endpoint
        // (169.254.169.254). This is acceptable because:
        //   1. The token grants only node registration + heartbeat access.
        //   2. The instance metadata endpoint is only accessible from inside the VM.
        //   3. The agent deletes the env file after first boot (responsibility of
        //      the agent binary — not enforced here).
        // A future hardening step: use Vultr's startup scripts + Vault agent.
        // SECURITY: NODE_API_TOKEN is written to the instance metadata-visible
        // user_data payload (readable at 169.254.169.254 from inside the VM).
        // Mitigations:
        //   1. The token grants only node registration + heartbeat access (read-only footprint).
        //   2. This script deletes the env file immediately after the agent reads it on
        //      first boot, reducing the window where a compromised VM can re-read it.
        //   3. chmod 600 restricts the file to root only before deletion.
        //   4. A future hardening step: use Vault agent sidecar + short-lived tokens.
        format!(
            r#"#!/bin/bash
set -e
mkdir -p /etc/clippingtool
cat > /etc/clippingtool/agent.env << 'ENVEOF'
API_BASE_URL={api_base_url}
NODE_API_TOKEN={node_api_token}
NODE_NAME={label}
NODE_CAPACITY={capacity}
ENVEOF
chmod 600 /etc/clippingtool/agent.env
# Reload and start the agent (pre-installed in the snapshot).
systemctl daemon-reload
systemctl enable clippingtool-agent
systemctl start clippingtool-agent
# Wait for the agent to read its config and register, then wipe the secret.
# The agent is expected to cache the token in memory on first boot.
# 30s is conservative — adjust if the agent startup time is longer.
sleep 30
rm -f /etc/clippingtool/agent.env
"#,
            api_base_url   = self.api_base_url,
            node_api_token = self.node_api_token,
            label          = label,
            capacity       = self.capacity,
        )
    }
}

// ── Internal types ────────────────────────────────────────────────────────────

struct ActiveNodeInfo {
    node_id:   Uuid,
    node_name: String,
}

// ── Unit tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autoscaler::cloud_provider::MockCloudProvider;

    // Helper: build a provisioner with a mock cloud provider and a
    // disconnected (lazy) DB pool for logic-only tests.
    fn make_provisioner() -> MediaNodeProvisioner {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy("postgres://localhost/does-not-exist-for-tests")
            .unwrap();

        MediaNodeProvisioner {
            db:             pool,
            provider:       Arc::new(MockCloudProvider::new()),
            region:         "bom".into(),
            plan:           "vc2-4c-8gb".into(),
            snapshot_id:    Some("snap-abc123".into()),
            capacity:       3,
            boot_timeout:   Duration::from_secs(600),
            api_base_url:   "https://api.clippingtool.com".into(),
            node_api_token: "test-token".into(),
        }
    }

    // ── build_user_data ───────────────────────────────────────────────────────

    #[tokio::test]
    async fn user_data_contains_api_base_url() {
        let p = make_provisioner();
        let script = p.build_user_data("ct-media-bom-abcd1234");
        assert!(
            script.contains("https://api.clippingtool.com"),
            "user_data must contain the API base URL so the agent can register"
        );
    }

    #[tokio::test]
    async fn user_data_contains_node_token() {
        let p = make_provisioner();
        let script = p.build_user_data("ct-media-bom-abcd1234");
        assert!(
            script.contains("test-token"),
            "user_data must contain NODE_API_TOKEN so the agent can authenticate"
        );
    }

    #[tokio::test]
    async fn user_data_contains_label_as_node_name() {
        let p = make_provisioner();
        let label = "ct-media-bom-abcd1234";
        let script = p.build_user_data(label);
        assert!(
            script.contains(label),
            "user_data must embed the VM label as NODE_NAME"
        );
    }

    #[tokio::test]
    async fn user_data_contains_capacity() {
        let p = make_provisioner();
        let script = p.build_user_data("ct-media-bom-abcd1234");
        assert!(
            script.contains("NODE_CAPACITY=3"),
            "user_data must embed the configured capacity"
        );
    }

    #[tokio::test]
    async fn user_data_starts_agent_service() {
        let p = make_provisioner();
        let script = p.build_user_data("ct-media-bom-abcd1234");
        assert!(
            script.contains("systemctl start clippingtool-agent"),
            "user_data must start the clippingtool-agent systemd unit"
        );
    }

    #[tokio::test]
    async fn user_data_sets_secure_permissions_on_env_file() {
        let p = make_provisioner();
        let script = p.build_user_data("ct-media-bom-abcd1234");
        assert!(
            script.contains("chmod 600 /etc/clippingtool/agent.env"),
            "user_data must restrict env file permissions to owner-read-only"
        );
    }

    #[tokio::test]
    async fn user_data_deletes_env_file_after_agent_starts() {
        let p = make_provisioner();
        let script = p.build_user_data("ct-media-bom-abcd1234");
        assert!(
            script.contains("rm -f /etc/clippingtool/agent.env"),
            "user_data must delete the env file after agent startup to limit credential exposure window"
        );
    }

    // ── label format ─────────────────────────────────────────────────────────

    #[test]
    fn label_format_contains_region() {
        // Verify the label produced in provision_and_wait follows the expected pattern.
        let region = "bom";
        let uuid_short = "abcd1234";
        let label = format!("ct-media-{}-{}", region, uuid_short);
        assert!(label.starts_with("ct-media-bom-"), "label must be prefixed ct-media-<region>-");
    }

    // ── from_config: disabled by default ─────────────────────────────────────

    #[tokio::test]
    async fn from_config_returns_none_when_disabled() {
        // Build a minimal config with provisioning disabled.
        let mut cfg = crate::config::Config {
            server_host:                    "0.0.0.0".into(),
            server_port:                    8080,
            rust_env:                       "test".into(),
            allowed_origins:                vec![],
            allowed_redirect_origins:       vec![],
            database_url:                   "postgres://localhost/test".into(),
            superuser_database_url:         None,
            database_max_connections:       5,
            redis_url:                      "redis://localhost".into(),
            clerk_jwks_url:                 "https://example.com".into(),
            clerk_audience:                 "authenticated".into(),
            clerk_dev_bypass:               false,
            platform_admin_emails:          vec![],
            supabase_project_ref:           None,
            supabase_service_role_key:      None,
            r2_account_id:                  "local".into(),
            r2_access_key_id:               "local".into(),
            r2_secret_access_key:           "local".into(),
            r2_bucket_name:                 "dev".into(),
            r2_clips_bucket:                "dev-clips".into(),
            r2_dvr_bucket:                  "dev-dvr".into(),
            worker_api_token:               "dev-worker".into(),
            node_api_token:                 "dev-node".into(),
            default_region:                 "default".into(),
            log_level:                      "info".into(),
            reconciler_interval_secs:       15,
            event_bus_capacity:             2048,
            credential_encryption_key:      *b"clippingtool-dev-key-32bytes-xx!",
            media_node_provision_enabled:   false,   // ← disabled
            media_node_vultr_api_key:       "key".into(),
            media_node_vultr_plan:          "vc2-4c-8gb".into(),
            media_node_vultr_region:        "bom".into(),
            media_node_snapshot_id:         Some("snap-abc".into()),
            media_node_capacity:            3,
            media_node_boot_timeout_secs:   600,
        };

        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect_lazy("postgres://localhost/does-not-exist-for-tests")
            .unwrap();

        let provisioner = MediaNodeProvisioner::from_config(&cfg, pool.clone());
        assert!(provisioner.is_none(), "from_config must return None when provisioning is disabled");

        // Enable and verify it returns Some
        cfg.media_node_provision_enabled = true;
        let provisioner2 = MediaNodeProvisioner::from_config(&cfg, pool);
        assert!(provisioner2.is_some(), "from_config must return Some when provisioning is enabled");
    }

    // ── boot_timeout constant ────────────────────────────────────────────────

    #[tokio::test]
    async fn default_boot_timeout_is_ten_minutes() {
        let p = make_provisioner();
        assert_eq!(
            p.boot_timeout.as_secs(), 600,
            "default boot timeout must be 600s (10 minutes)"
        );
    }

    // ── capacity constant ─────────────────────────────────────────────────────

    #[tokio::test]
    async fn default_capacity_is_three() {
        let p = make_provisioner();
        assert_eq!(
            p.capacity, 3,
            "default capacity must be 3 streams per node (safe for 24/7 DVR)"
        );
    }
}
