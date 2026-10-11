//! Hybrid Read Path Client for Worker (Architecture Revision 2).
//!
//! Fast-path retrieval of recording segments:
//! 1. Attempts private VPC fetch directly from media-node NVMe HTTP endpoint
//!    (`GET http://<node_ip>:<read_port>/segments/<stream_id>/<filename>`).
//! 2. If node returns 404 (pruned after 12h) or connection times out/fails,
//!    falls back seamlessly to Cloudflare R2 object storage.

use anyhow::{Context, Result};
use reqwest::Client;
use std::path::Path;
use std::time::Duration;
use tracing::debug;

use crate::storage::r2::R2Client;

#[allow(dead_code)]
pub struct HybridSegmentReader {
    client: Client,
    r2: R2Client,
    node_api_token: String,
}

#[allow(dead_code)]
impl HybridSegmentReader {
    pub fn new(r2: R2Client, node_api_token: String) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(5)) // Fast timeout for NVMe node read
            .build()
            .unwrap_or_default();

        Self {
            client,
            r2,
            node_api_token,
        }
    }

    /// Retrieve a segment to local_path.
    /// Tries node NVMe read first, falls back to R2.
    pub async fn fetch_segment(
        &self,
        node_url_opt: Option<&str>,
        stream_id: &str,
        filename: &str,
        r2_key: &str,
        local_path: &Path,
    ) -> Result<()> {
        // 1. Try local media-node NVMe endpoint if URL provided
        if let Some(base_url) = node_url_opt {
            let node_endpoint = format!(
                "{}/segments/{}/{}",
                base_url.trim_end_matches('/'),
                stream_id,
                filename
            );

            match self
                .client
                .get(&node_endpoint)
                .bearer_auth(&self.node_api_token)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    let bytes = resp.bytes().await?;
                    if let Some(parent) = local_path.parent() {
                        tokio::fs::create_dir_all(parent).await.ok();
                    }
                    tokio::fs::write(local_path, &bytes).await?;
                    debug!(endpoint = %node_endpoint, "segment retrieved from media-node NVMe");
                    return Ok(());
                }
                Ok(resp) => {
                    debug!(
                        status = %resp.status(),
                        "node returned non-200; falling back to R2"
                    );
                }
                Err(e) => {
                    debug!(err = %e, "node connection failed; falling back to R2");
                }
            }
        }

        // 2. Fallback to Cloudflare R2
        self.r2
            .download_file(r2_key, local_path)
            .await
            .with_context(|| format!("hybrid fetch failed: R2 download error for key '{}'", r2_key))?;

        debug!(key = %r2_key, "segment retrieved from R2 storage");
        Ok(())
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn test_format_node_endpoint() {
        let base = "http://10.0.0.5:9995";
        let stream = "s1";
        let file = "1000_1.ts";
        let url = format!("{}/segments/{}/{}", base.trim_end_matches('/'), stream, file);
        assert_eq!(url, "http://10.0.0.5:9995/segments/s1/1000_1.ts");
    }
}
