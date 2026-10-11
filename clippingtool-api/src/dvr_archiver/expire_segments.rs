//! Exact Retention Sweeper for Tiered DVR (Architecture Revision 2).
//!
//! Enforces tenant-configured `organizations.dvr_window_hours` (default 48h).
//! Purges segments and manifests older than the retention window from both
//! the PostgreSQL metadata database and Cloudflare R2 object storage.

use anyhow::{Context, Result};
use chrono::Utc;
use sqlx::PgPool;
use tracing::{debug, info};
use uuid::Uuid;

use crate::config::Config;

#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct SweeperReport {
    pub expired_segments_deleted: u64,
    pub expired_manifests_deleted: u64,
    pub streams_processed: u64,
}

pub struct RetentionSweeper;

impl RetentionSweeper {
    /// Execute a retention sweep across all organizations and streams.
    pub async fn sweep_expired(pool: &PgPool, cfg: &Config) -> Result<SweeperReport> {
        let mut report = SweeperReport::default();

        // 1. Fetch distinct streams with their organization's dvr_window_hours
        let streams = sqlx::query(
            r#"
            SELECT
                s.id as stream_id,
                s.organization_id,
                COALESCE(o.dvr_window_hours, 48) as dvr_window_hours
            FROM streams s
            JOIN organizations o ON o.id = s.organization_id
            WHERE s.deleted_at IS NULL
            "#
        )
        .fetch_all(pool)
        .await
        .context("failed querying streams for retention sweep")?;

        let now = Utc::now();
        let client = reqwest::Client::new();

        for row in streams {
            use sqlx::Row;
            let stream_id: Uuid = row.try_get("stream_id")?;
            let _org_id: Uuid = row.try_get("organization_id")?;
            let window_hours: i32 = row.try_get("dvr_window_hours").unwrap_or(48);

            report.streams_processed += 1;
            let cutoff = now - chrono::Duration::hours(window_hours as i64);

            // Fetch expired segments for R2 deletion (batch limit 500)
            let expired_segments = sqlx::query(
                r#"
                SELECT id, storage_path, COALESCE(object_key, storage_path) as object_key
                FROM recording_segments
                WHERE stream_id = $1 AND start_time < $2
                LIMIT 500
                "#
            )
            .bind(stream_id)
            .bind(cutoff)
            .fetch_all(pool)
            .await?;

            if !expired_segments.is_empty() {
                let mut segment_ids = Vec::with_capacity(expired_segments.len());

                for seg in &expired_segments {
                    let seg_id: Uuid = seg.try_get("id")?;
                    let object_key: String = seg.try_get("object_key")?;
                    segment_ids.push(seg_id);

                    // Delete from R2 DVR bucket
                    if cfg.r2_account_id == "local" || cfg.r2_account_id == "dev" || cfg.r2_account_id == "mock" {
                        let mock_path = std::path::Path::new("/tmp/clippingtool/r2").join(&object_key);
                        let _ = tokio::fs::remove_file(mock_path).await;
                    } else {
                        let url = format!(
                            "https://{}.r2.cloudflarestorage.com/{}/{}",
                            cfg.r2_account_id, cfg.r2_dvr_bucket, object_key
                        );
                        let _ = client.delete(&url).send().await;
                    }
                }

                // Delete records from database
                let deleted = sqlx::query(
                    "DELETE FROM recording_segments WHERE id = ANY($1)"
                )
                .bind(&segment_ids)
                .execute(pool)
                .await?;

                report.expired_segments_deleted += deleted.rows_affected();
                debug!(
                    stream_id = %stream_id,
                    count = deleted.rows_affected(),
                    "pruned expired recording segments"
                );
            }

            // Also clean up old hourly_manifests past window
            let manifests_deleted = sqlx::query(
                r#"
                DELETE FROM hourly_manifests
                WHERE stream_id = $1 AND hour_timestamp < $2
                "#
            )
            .bind(stream_id)
            .bind(cutoff)
            .execute(pool)
            .await?;

            report.expired_manifests_deleted += manifests_deleted.rows_affected();
        }

        if report.expired_segments_deleted > 0 {
            info!(
                segments = report.expired_segments_deleted,
                manifests = report.expired_manifests_deleted,
                "retention sweep completed"
            );
        }

        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sweeper_report_initialization() {
        let r = SweeperReport::default();
        assert_eq!(r.expired_segments_deleted, 0);
        assert_eq!(r.streams_processed, 0);
    }
}
