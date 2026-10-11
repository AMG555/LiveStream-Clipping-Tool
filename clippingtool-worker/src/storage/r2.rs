//! Cloudflare R2 client wrapper with local mock fallback.
//!
//! R2 is S3-compatible, so we use the AWS SDK with a custom endpoint.
//! In local dev mode (r2_account_id == "local" | "dev" | "mock"), operations
//! fall back to local disk storage under /tmp/clippingtool/r2 to enable testing
//! without Cloudflare credentials.

use anyhow::{Context, Result};
use aws_config::{BehaviorVersion, Region};
use aws_credential_types::Credentials;
use aws_sdk_s3::{
    config::Builder as S3ConfigBuilder,
    primitives::ByteStream,
    Client as S3Client,
};
use std::path::Path;
use tracing::{info, instrument};

use crate::config::Config;

/// R2 storage client.
pub struct R2Client {
    client:        S3Client,
    bucket_name:   String,
    is_local_mock: bool,
}

impl R2Client {
    /// Construct a new R2 client from config.
    pub async fn new(cfg: &Config) -> Self {
        let is_local_mock = cfg.r2_account_id == "local"
            || cfg.r2_account_id == "dev"
            || cfg.r2_account_id == "mock";

        let credentials = Credentials::new(
            &cfg.r2_access_key_id,
            &cfg.r2_secret_access_key,
            None,  // session token
            None,  // expiry
            "r2-static",
        );

        let sdk_config = aws_config::defaults(BehaviorVersion::latest())
            .credentials_provider(credentials)
            .region(Region::new("auto"))
            .endpoint_url(&cfg.r2_endpoint())
            .load()
            .await;

        let s3_config = S3ConfigBuilder::from(&sdk_config)
            .force_path_style(true) // R2 requires path-style
            .build();

        Self {
            client:        S3Client::from_conf(s3_config),
            bucket_name:   cfg.r2_bucket_name.clone(),
            is_local_mock,
        }
    }

    /// Upload a local file to R2 (or local mock in dev).
    #[instrument(skip(self, local_path), fields(r2_key = r2_key))]
    pub async fn upload_file(
        &self,
        r2_key:       &str,
        local_path:   &Path,
        content_type: &str,
    ) -> Result<()> {
        if self.is_local_mock {
            let mock_path = std::path::Path::new("/tmp/clippingtool/r2").join(r2_key);
            if let Some(parent) = mock_path.parent() {
                tokio::fs::create_dir_all(parent).await.ok();
            }
            tokio::fs::copy(local_path, &mock_path).await.ok();
            info!(r2_key = r2_key, mock_path = %mock_path.display(), "r2 (local dev): file stored in local storage");
            return Ok(());
        }

        let file_size = tokio::fs::metadata(local_path)
            .await
            .with_context(|| format!("failed to stat '{}'", local_path.display()))?
            .len();

        let byte_stream = ByteStream::from_path(local_path)
            .await
            .with_context(|| format!("failed to create ByteStream from '{}'", local_path.display()))?;

        self.client
            .put_object()
            .bucket(&self.bucket_name)
            .key(r2_key)
            .content_type(content_type)
            .content_length(file_size as i64)
            .body(byte_stream)
            .send()
            .await
            .with_context(|| format!("R2 upload failed for key '{}'", r2_key))?;

        info!(
            r2_key    = r2_key,
            bytes     = file_size,
            "r2: upload complete"
        );

        Ok(())
    }

    /// Upload raw bytes to R2.
    #[allow(dead_code)]
    pub async fn upload_bytes(
        &self,
        r2_key:       &str,
        data:         Vec<u8>,
        content_type: &str,
    ) -> Result<()> {
        if self.is_local_mock {
            let mock_path = std::path::Path::new("/tmp/clippingtool/r2").join(r2_key);
            if let Some(parent) = mock_path.parent() {
                tokio::fs::create_dir_all(parent).await.ok();
            }
            tokio::fs::write(&mock_path, &data).await.ok();
            info!(r2_key = r2_key, mock_path = %mock_path.display(), "r2 (local dev): bytes stored in local storage");
            return Ok(());
        }

        let size = data.len() as i64;

        self.client
            .put_object()
            .bucket(&self.bucket_name)
            .key(r2_key)
            .content_type(content_type)
            .content_length(size)
            .body(ByteStream::from(data))
            .send()
            .await
            .with_context(|| format!("R2 upload_bytes failed for key '{}'", r2_key))?;

        Ok(())
    }

    /// Download an R2 object to a local file.
    #[instrument(skip(self, local_path), fields(r2_key = r2_key))]
    pub async fn download_file(
        &self,
        r2_key:     &str,
        local_path: &Path,
    ) -> Result<()> {
        if self.is_local_mock {
            let mock_path = std::path::Path::new("/tmp/clippingtool/r2").join(r2_key);
            if let Some(parent) = local_path.parent() {
                tokio::fs::create_dir_all(parent).await?;
            }
            tokio::fs::copy(&mock_path, local_path).await.ok();
            info!(r2_key = r2_key, "r2 (local dev): download served from local mock");
            return Ok(());
        }

        if let Some(parent) = local_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let output = self.client
            .get_object()
            .bucket(&self.bucket_name)
            .key(r2_key)
            .send()
            .await
            .with_context(|| format!("R2 download failed for key '{}'", r2_key))?;

        let bytes = output.body.collect().await
            .context("failed to collect R2 response body")?
            .into_bytes();

        tokio::fs::write(local_path, bytes)
            .await
            .with_context(|| format!("failed to write downloaded file to '{}'", local_path.display()))?;

        info!(r2_key = r2_key, local_path = %local_path.display(), "r2: download complete");
        Ok(())
    }

    /// Delete an object from R2.
    #[allow(dead_code)]
    pub async fn delete_object(&self, r2_key: &str) -> Result<()> {
        if self.is_local_mock {
            let mock_path = std::path::Path::new("/tmp/clippingtool/r2").join(r2_key);
            tokio::fs::remove_file(&mock_path).await.ok();
            return Ok(());
        }

        self.client
            .delete_object()
            .bucket(&self.bucket_name)
            .key(r2_key)
            .send()
            .await
            .with_context(|| format!("R2 delete failed for key '{}'", r2_key))?;
        Ok(())
    }

    /// Check if a key exists in R2.
    #[allow(dead_code)]
    pub async fn object_exists(&self, r2_key: &str) -> bool {
        if self.is_local_mock {
            let mock_path = std::path::Path::new("/tmp/clippingtool/r2").join(r2_key);
            return mock_path.exists();
        }

        self.client
            .head_object()
            .bucket(&self.bucket_name)
            .key(r2_key)
            .send()
            .await
            .is_ok()
    }
}
