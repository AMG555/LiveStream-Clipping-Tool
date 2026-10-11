//! Disaster Recovery Index Rebuilder (Architecture Revision 2).
//!
//! Rebuilds PostgreSQL `recording_segments` and `hourly_manifests` tables directly
//! from sealed `MANIFEST.json` files stored in Cloudflare R2 object storage.
//!
//! Enables zero-data-loss database disaster recovery without relying solely
//! on PostgreSQL database snapshots.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

use crate::dvr_archiver::seal_hour::HourlyManifestPayload;

#[derive(Debug, Clone, Default)]
pub struct RebuildReport {
    pub manifests_processed: usize,
    pub segments_restored: usize,
}

pub struct IndexRebuilder;

impl IndexRebuilder {
    /// Ingest and restore a single parsed HourlyManifestPayload into PostgreSQL.
    pub async fn restore_manifest(
        pool: &PgPool,
        manifest: &HourlyManifestPayload,
    ) -> Result<usize> {
        let mut count = 0;

        for seg in &manifest.segments {
            let start_time = DateTime::<Utc>::from_timestamp_millis(seg.start_epoch_ms)
                .unwrap_or_else(|| Utc::now());

            sqlx::query(
                r#"
                INSERT INTO recording_segments (
                    organization_id, stream_id, storage_path, object_key,
                    file_size_bytes, start_time, duration_ms, seq, checksum,
                    discontinuity, verified_at, updated_at
                )
                VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, NOW(), NOW())
                ON CONFLICT (stream_id, storage_path) DO UPDATE SET
                    object_key = EXCLUDED.object_key,
                    file_size_bytes = EXCLUDED.file_size_bytes,
                    start_time = EXCLUDED.start_time,
                    duration_ms = EXCLUDED.duration_ms,
                    seq = EXCLUDED.seq,
                    checksum = EXCLUDED.checksum,
                    discontinuity = EXCLUDED.discontinuity,
                    verified_at = EXCLUDED.verified_at,
                    updated_at = NOW()
                "#,
            )
            .bind(manifest.organization_id)
            .bind(manifest.stream_id)
            .bind(&seg.object_key)
            .bind(&seg.object_key)
            .bind(seg.file_size_bytes)
            .bind(start_time)
            .bind(seg.duration_ms)
            .bind(seg.seq)
            .bind(&seg.checksum)
            .bind(seg.discontinuity)
            .execute(pool)
            .await?;

            count += 1;
        }

        // Also record in hourly_manifests
        let manifest_key = crate::dvr_archiver::seal_hour::format_manifest_key(
            &manifest.organization_id,
            &manifest.stream_id,
            manifest.hour_timestamp,
        );

        sqlx::query(
            r#"
            INSERT INTO hourly_manifests (
                organization_id, stream_id, hour_timestamp, manifest_key,
                segment_count, total_bytes, is_complete, sealed_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, TRUE, $7)
            ON CONFLICT (stream_id, hour_timestamp) DO UPDATE SET
                segment_count = EXCLUDED.segment_count,
                total_bytes = EXCLUDED.total_bytes,
                sealed_at = EXCLUDED.sealed_at
            "#,
        )
        .bind(manifest.organization_id)
        .bind(manifest.stream_id)
        .bind(manifest.hour_timestamp)
        .bind(manifest_key)
        .bind(manifest.segment_count as i32)
        .bind(manifest.total_bytes)
        .bind(manifest.sealed_at)
        .execute(pool)
        .await?;

        Ok(count)
    }

    /// Rebuild index from raw JSON string (e.g. read from S3/R2 or local mock).
    pub async fn rebuild_from_json(pool: &PgPool, json_str: &str) -> Result<usize> {
        let manifest: HourlyManifestPayload = serde_json::from_str(json_str)
            .context("failed parsing manifest JSON")?;
        Self::restore_manifest(pool, &manifest).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_manifest_deserialization() {
        let json = r#"{
            "version": "2.0",
            "stream_id": "00000000-0000-0000-0000-000000000001",
            "organization_id": "00000000-0000-0000-0000-000000000002",
            "hour_timestamp": "2026-10-11T12:00:00Z",
            "sealed_at": "2026-10-11T13:00:00Z",
            "segment_count": 1,
            "total_bytes": 1024,
            "segments": [
                {
                    "seq": 0,
                    "object_key": "dvr/org/stream/2026/10/11/12/1000_0.ts",
                    "file_size_bytes": 1024,
                    "start_epoch_ms": 1700000000000,
                    "duration_ms": 4000,
                    "checksum": "etag-xyz",
                    "discontinuity": false
                }
            ]
        }"#;

        let payload: HourlyManifestPayload = serde_json::from_str(json).unwrap();
        assert_eq!(payload.version, "2.0");
        assert_eq!(payload.segments.len(), 1);
        assert_eq!(payload.segments[0].seq, 0);
    }
}
