//! Cloud provider REST API clients for automated burst VM management.

use std::collections::HashMap;
use std::sync::Arc;
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tracing::info;

/// Specification for creating a burst VM instance.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateInstanceRequest {
    pub label: String,
    pub region: String,
    pub plan: String,
    pub snapshot_id: Option<String>,
    pub pool_type: String,
    pub user_data: Option<String>,
}

/// Metadata about a running or provisioned cloud VM.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstanceInfo {
    pub id: String,
    pub label: String,
    pub region: String,
    pub plan: String,
    pub status: String,
    pub ip_address: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[async_trait]
pub trait CloudProvider: Send + Sync {
    /// Boot a new burst VM.
    async fn create_instance(&self, req: CreateInstanceRequest) -> Result<InstanceInfo>;
    /// Destroy a burst VM by ID.
    async fn destroy_instance(&self, instance_id: &str) -> Result<()>;
    /// Query instance status.
    async fn get_instance_status(&self, instance_id: &str) -> Result<String>;
}

// ── MOCK / NOOP PROVIDER (Local dev, automated tests, and fallback) ───────────
//
// Also used in production as the fallback when no API key is configured.
// This is intentional: the autoscaler degrades gracefully to a no-op rather
// than crashing. For a strict production deployment, set the correct
// AUTOSCALE_CLOUD_PROVIDER and API key so the real provider is selected.
//
// TODO: rename to NoopCloudProvider in a future breaking change to clarify
//       intent and remove the "mock" naming from production code paths.

#[derive(Debug, Default)]
pub struct MockCloudProvider {
    instances: Arc<Mutex<HashMap<String, InstanceInfo>>>,
}

impl MockCloudProvider {
    pub fn new() -> Self {
        Self {
            instances: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Number of currently simulated instances (test helper).
    pub async fn count(&self) -> usize {
        self.instances.lock().await.len()
    }
}

#[async_trait]
impl CloudProvider for MockCloudProvider {
    async fn create_instance(&self, req: CreateInstanceRequest) -> Result<InstanceInfo> {
        let id = format!("mock-inst-{}", uuid::Uuid::new_v4());
        let info = InstanceInfo {
            id: id.clone(),
            label: req.label,
            region: req.region,
            plan: req.plan,
            status: "running".to_string(),
            ip_address: Some("127.0.0.1".to_string()),
            created_at: chrono::Utc::now(),
        };

        info!(instance_id = %id, "mock cloud provider: created burst instance");
        self.instances.lock().await.insert(id, info.clone());
        Ok(info)
    }

    async fn destroy_instance(&self, instance_id: &str) -> Result<()> {
        let mut map = self.instances.lock().await;
        if map.remove(instance_id).is_some() {
            info!(instance_id = %instance_id, "mock cloud provider: destroyed burst instance");
            Ok(())
        } else {
            Err(anyhow!("instance not found: {}", instance_id))
        }
    }

    async fn get_instance_status(&self, instance_id: &str) -> Result<String> {
        let map = self.instances.lock().await;
        map.get(instance_id)
            .map(|i| i.status.clone())
            .ok_or_else(|| anyhow!("instance not found"))
    }
}

// ── VULTR PROVIDER (REST API v2) ─────────────────────────────────────────────

pub struct VultrProvider {
    client: reqwest::Client,
    api_key: String,
}

impl VultrProvider {
    pub fn new(api_key: String) -> Self {
        Self {
            client: reqwest::Client::new(),
            api_key,
        }
    }
}

#[derive(Serialize)]
struct VultrCreatePayload {
    region: String,
    plan: String,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    snapshot_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_data: Option<String>,
    backups: String,
}

#[derive(Deserialize)]
struct VultrInstanceResponse {
    instance: VultrInstanceData,
}

#[derive(Deserialize)]
struct VultrInstanceData {
    id: String,
    label: String,
    region: String,
    plan: String,
    status: String,
    main_ip: Option<String>,
}

#[async_trait]
impl CloudProvider for VultrProvider {
    async fn create_instance(&self, req: CreateInstanceRequest) -> Result<InstanceInfo> {
        let payload = VultrCreatePayload {
            region: req.region.clone(),
            plan: req.plan.clone(),
            label: req.label.clone(),
            snapshot_id: req.snapshot_id,
            user_data: req.user_data,
            backups: "disabled".to_string(),
        };

        let res = self.client
            .post("https://api.vultr.com/v2/instances")
            .bearer_auth(&self.api_key)
            .json(&payload)
            .send()
            .await?;

        if !res.status().is_success() {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            return Err(anyhow!("vultr create instance failed ({status}): {text}"));
        }

        let data: VultrInstanceResponse = res.json().await?;
        Ok(InstanceInfo {
            id: data.instance.id,
            label: data.instance.label,
            region: data.instance.region,
            plan: data.instance.plan,
            status: data.instance.status,
            ip_address: data.instance.main_ip,
            created_at: chrono::Utc::now(),
        })
    }

    async fn destroy_instance(&self, instance_id: &str) -> Result<()> {
        let url = format!("https://api.vultr.com/v2/instances/{}", instance_id);
        let res = self.client
            .delete(&url)
            .bearer_auth(&self.api_key)
            .send()
            .await?;

        if res.status().is_success() || res.status() == reqwest::StatusCode::NOT_FOUND {
            Ok(())
        } else {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            Err(anyhow!("vultr delete instance failed ({status}): {text}"))
        }
    }

    async fn get_instance_status(&self, instance_id: &str) -> Result<String> {
        let url = format!("https://api.vultr.com/v2/instances/{}", instance_id);
        let res = self.client
            .get(&url)
            .bearer_auth(&self.api_key)
            .send()
            .await?;

        if !res.status().is_success() {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            return Err(anyhow!("vultr get instance status failed ({status}): {text}"));
        }

        let data: VultrInstanceResponse = res.json().await?;
        Ok(data.instance.status)
    }
}

// ── HETZNER PROVIDER (REST API v1) ───────────────────────────────────────────

pub struct HetznerProvider {
    client: reqwest::Client,
    api_token: String,
}

impl HetznerProvider {
    pub fn new(api_token: String) -> Self {
        Self {
            client: reqwest::Client::new(),
            api_token,
        }
    }
}

#[async_trait]
impl CloudProvider for HetznerProvider {
    async fn create_instance(&self, req: CreateInstanceRequest) -> Result<InstanceInfo> {
        let payload = serde_json::json!({
            "name": req.label,
            "server_type": req.plan,
            "location": req.region,
            "image": req.snapshot_id.unwrap_or_else(|| "ubuntu-24.04".to_string()),
            "user_data": req.user_data,
        });

        let res = self.client
            .post("https://api.hetzner.cloud/v1/servers")
            .bearer_auth(&self.api_token)
            .json(&payload)
            .send()
            .await?;

        if !res.status().is_success() {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            return Err(anyhow!("hetzner create server failed ({status}): {text}"));
        }

        let json: serde_json::Value = res.json().await?;
        let id = json["server"]["id"].to_string();
        let ip = json["server"]["public_net"]["ipv4"]["ip"].as_str().map(|s| s.to_string());

        Ok(InstanceInfo {
            id,
            label: req.label,
            region: req.region,
            plan: req.plan,
            status: "running".to_string(),
            ip_address: ip,
            created_at: chrono::Utc::now(),
        })
    }

    async fn destroy_instance(&self, instance_id: &str) -> Result<()> {
        let url = format!("https://api.hetzner.cloud/v1/servers/{}", instance_id);
        let res = self.client
            .delete(&url)
            .bearer_auth(&self.api_token)
            .send()
            .await?;

        if res.status().is_success() || res.status() == reqwest::StatusCode::NOT_FOUND {
            Ok(())
        } else {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            Err(anyhow!("hetzner delete server failed ({status}): {text}"))
        }
    }

    async fn get_instance_status(&self, instance_id: &str) -> Result<String> {
        let url = format!("https://api.hetzner.cloud/v1/servers/{}", instance_id);
        let res = self.client
            .get(&url)
            .bearer_auth(&self.api_token)
            .send()
            .await?;

        if !res.status().is_success() {
            let status = res.status();
            let text = res.text().await.unwrap_or_default();
            return Err(anyhow!("hetzner get server status failed ({status}): {text}"));
        }

        let json: serde_json::Value = res.json().await?;
        Ok(json["server"]["status"].as_str().unwrap_or("unknown").to_string())
    }
}
