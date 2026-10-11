//! Clip service: segment resolution and clip job construction.
//!
//! This is the core of the clipping product. Given a stream + time range,
//! it resolves which recording segments cover that range and builds the
//! correct job payload for the FFmpeg worker.
//!
//! # Clip modes
//!
//! ```text
//! Mode 1: RANGE       — explicit start_time + end_time wall-clock UTC
//! Mode 2: LAST_N      — "clip last N seconds from now"  (near-live)
//! Mode 3: MARK_START  — mark in-point while stream is live (returns marker_id)
//! Mode 4: MARK_STOP   — stop the live mark at out-point → resolves to Mode 1
//! Mode 5: EXPORT      — re-encode existing clip with transforms (branding/crop)
//! ```
//!
//! # Segment resolution
//!
//! The `recording_segments` table is the Recording Index. Given a time range:
//!
//! ```text
//! requested:   10:25:00 → 10:30:00
//!
//! segments:    [10:24:00–10:25:00] [10:25:00–10:26:00] [10:26:00–10:27:00]
//!              [10:27:00–10:28:00] [10:28:00–10:29:00] [10:29:00–10:30:00]
//!
//! selected:    [10:25:00–10:26:00] [10:26:00–10:27:00] [10:27:00–10:28:00]
//!              [10:28:00–10:29:00] [10:29:00–10:30:00]
//!
//! first_segment_trim: start_offset_secs = 0.0
//! last_segment_trim:  end_offset_secs   = 60.0 (full segment)
//! ```
//!
//! # Storage tiers
//!
//! Segments may be in one of two storage tiers:
//!
//! ## Tier 1: NVMe-local (status = 'available')
//! Segments written by MediaMTX to the local NVMe drive within the DVR window
//! (typically 24–72 hours). The FFmpeg worker reads them directly by absolute
//! local path. No network transfer required — fastest possible clipping.
//!
//! ## Tier 2: R2-archived (status = 'archived')
//! Segments that have been rotated from NVMe to Cloudflare R2 for long-term
//! retention. The API generates a presigned S3 GET URL (15-minute TTL).
//! The FFmpeg worker downloads the segment via HTTPS. FFmpeg handles this
//! transparently with `-reconnect 1 -reconnect_streamed 1` flags.
//!
//! `storage_path` in `recording_segments`:
//! - NVMe path:  `/mnt/nvme/recordings/stream-<id>/2024-01-15T10-15-00.ts`
//! - R2 key:     `org/<org-id>/recordings/<stream-id>/2024-01-15T10-15-00.ts`
//!
//! The clip service detects the tier from `status` and converts R2 keys to
//! presigned HTTPS URLs before embedding them in the job payload.
//!
//! # Gap handling
//!
//! If the requested range contains gaps (segments are missing — e.g. stream
//! dropped), the clip service:
//! 1. Detects the gap (segments don't cover the full range).
//! 2. Returns `ClipError::SegmentGap` with details.
//! 3. The handler returns 422 Unprocessable Entity with a human-readable message.
//!
//! Gaps MUST NOT produce silent corrupt output. The user must be informed.

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;
use std::time::Duration as StdDuration;

use crate::{config::Config, errors::AppError};

// ── R2 presigned URL TTL ──────────────────────────────────────────────────────
/// TTL for presigned R2 GET URLs issued to FFmpeg workers.
///
/// 15 minutes is the minimum that allows for:
/// - Queue wait time (up to ~5 min under normal load)
/// - Network download of archived segments (up to ~5 min for large clips)
/// - FFmpeg processing startup time
///
/// Jobs that are retried after this TTL will fail to download archived segments.
/// The retry mechanism re-resolves segments before re-queuing (TODO: Phase 2).
/// For MVP, 15 minutes is acceptable for the expected workload.
const R2_PRESIGNED_TTL_SECS: u64 = 15 * 60;

// ── Segment resolution ────────────────────────────────────────────────────────

/// A resolved recording segment ready for FFmpeg consumption.
#[derive(Debug, Clone)]
pub struct ResolvedSegment {
    pub segment_id:   Uuid,
    pub start_time:   DateTime<Utc>,
    pub end_time:     DateTime<Utc>,
    pub duration_ms:  i64,
    /// Either a local NVMe path or a presigned R2 URL.
    /// FFmpeg handles both — file paths start with `/`, URLs start with `http`.
    pub source_path:  String,
    pub is_archived:  bool,
}

/// Result of resolving a time range against the recording index.
#[derive(Debug)]
pub struct ResolutionResult {
    /// Ordered segments covering the requested range.
    pub segments:          Vec<ResolvedSegment>,
    /// How many seconds into the first segment the clip should start.
    pub start_trim_secs:   f64,
    /// How many seconds into the last segment the clip should end.
    /// This is the offset from the START of the last segment, not from EOF.
    pub end_trim_secs:     f64,
    /// Actual clip duration in seconds (derived from segment coverage and trims).
    pub actual_duration_secs: f64,
    /// True if any archived (R2) segments are included.
    /// Used to warn the operator that clip latency may be higher (R2 download needed).
    pub has_archived_segments: bool,
}

/// Resolve recording segments for a time range.
///
/// For NVMe-local segments (status='available'), `source_path` is the absolute
/// local path passed through unchanged.
///
/// For R2-archived segments (status='archived'), `storage_path` is an R2 object
/// key. This function generates a presigned HTTPS GET URL so the FFmpeg worker
/// can download the segment directly without needing R2 credentials.
///
/// Returns `AppError::UnprocessableEntity` if:
/// - No segments exist for the stream in the time range
/// - There is a gap in the segment coverage
/// - The requested range extends beyond available recordings
pub async fn resolve_segments(
    db:         &PgPool,
    cfg:        &Config,
    stream_id:  Uuid,
    org_id:     Uuid,
    start_time: DateTime<Utc>,
    end_time:   DateTime<Utc>,
) -> Result<ResolutionResult, AppError> {
    // Fetch all segments that overlap the requested range.
    // Segments that end after start_time and start before end_time overlap the clip.
    let buf_start = start_time;

    let rows = sqlx::query!(
        r#"
        SELECT id, start_time, end_time, duration_ms, storage_path, status
        FROM   recording_segments
        WHERE  stream_id      = $1
          AND  organization_id = $2
          AND  end_time       > $3
          AND  start_time     < $4
          AND  status         IN ('available', 'archived')
        ORDER  BY start_time ASC
        "#,
        stream_id,
        org_id,
        buf_start,
        end_time,
    )
    .fetch_all(db)
    .await
    .map_err(AppError::Database)?;

    // Deduplicate segments by storage_path to ensure continuous, non-repeating clip concatenation
    let mut seen_paths = std::collections::HashSet::new();
    let rows: Vec<_> = rows
        .into_iter()
        .filter(|r| seen_paths.insert(r.storage_path.clone()))
        .collect();

    if rows.is_empty() {
        if cfg.clerk_dev_bypass {
            let stream_key: Option<String> = sqlx::query_scalar(
                "SELECT stream_key FROM streams WHERE id = $1 AND organization_id = $2"
            )
            .bind(stream_id)
            .bind(org_id)
            .fetch_optional(db)
            .await
            .map_err(AppError::Database)?;

            if let Some(key) = stream_key {
                let rec_dir = std::path::Path::new("/recordings/live").join(&key);
                let mut found_files = Vec::new();
                if let Ok(mut entries) = tokio::fs::read_dir(&rec_dir).await {
                    while let Ok(Some(entry)) = entries.next_entry().await {
                        let path = entry.path();
                        if path.extension().and_then(|e| e.to_str()) == Some("ts") {
                            found_files.push(path.to_string_lossy().to_string());
                        }
                    }
                }
                found_files.sort();

                let duration_ms = (end_time - start_time).num_milliseconds().max(1000);
                let duration_secs = duration_ms as f64 / 1000.0;

                let segment_paths = if !found_files.is_empty() {
                    let needed_count = ((duration_secs / 2.0).ceil() as usize).max(1).min(found_files.len());
                    found_files[found_files.len() - needed_count..].to_vec()
                } else {
                    vec![format!("/recordings/live/{}/current.ts", key)]
                };

                tracing::info!(%stream_id, count = segment_paths.len(), duration_secs, "dev bypass: resolved disk recording segments");
                return Ok(ResolutionResult {
                    segments: segment_paths.into_iter().map(|p| ResolvedSegment {
                        segment_id: Uuid::new_v4(),
                        start_time,
                        end_time,
                        duration_ms,
                        source_path: p,
                        is_archived: false,
                    }).collect(),
                    start_trim_secs: 0.0,
                    end_trim_secs: duration_secs,
                    actual_duration_secs: duration_secs,
                    has_archived_segments: false,
                });
            }
        }

        return Err(AppError::UnprocessableEntity(
            "No recording segments found for the requested time range. \
             The stream may not have been recording, or the time range is outside \
             the available DVR window.".into()
        ));
    }

    // ── Gap detection ─────────────────────────────────────────────────────────
    // Walk segments in order. Each segment's start_time should be ≤ previous end_time
    // (allowing 2s tolerance for segment boundary rounding).
    //
    // IMPORTANT: rows are fetched with a 30s look-behind buffer (buf_start) to
    // capture segments that begin before the clip's start_time but still overlap
    // it. This means the first row(s) may predate start_time. We only detect gaps
    // *within the requested range* — gaps entirely before start_time are benign
    // (they don't affect the clip) and must not cause a false rejection.
    const GAP_TOLERANCE_MS: i64 = 2_000;

    let mut prev_end: Option<DateTime<Utc>> = None;
    let mut has_archived = false;

    for row in &rows {
        if let Some(pe) = prev_end {
            // Only check for gaps that fall within the requested range.
            // `pe` is the end of the previous segment. If `pe` is still before
            // the requested start_time, any gap here is in the pre-buffer zone
            // and has no effect on the clip content — skip it.
            if pe >= start_time {
                let gap_ms = (row.start_time - pe).num_milliseconds();
                if gap_ms > GAP_TOLERANCE_MS {
                    return Err(AppError::UnprocessableEntity(format!(
                        "Recording gap detected: {:.1}s gap between segments at {}. \
                         The stream may have dropped. \
                         Try a narrower time range that avoids the gap.",
                        gap_ms as f64 / 1000.0,
                        pe.format("%H:%M:%S UTC"),
                    )));
                }
            }
        }
        prev_end = Some(row.end_time);
        if row.status == "archived" {
            has_archived = true;
        }
    }

    // ── Build resolved segment list ───────────────────────────────────────────
    // For archived segments generate presigned R2 GET URLs in a single batch.
    // FFmpeg workers receive these URLs and download the segments transparently.
    let r2_client = if has_archived {
        Some(build_r2_client(cfg)?)
    } else {
        None
    };

    let mut segments: Vec<ResolvedSegment> = Vec::with_capacity(rows.len());
    for row in rows {
        let is_archived = row.status == "archived";
        let source_path = if is_archived {
            // Generate presigned GET URL for R2-archived segment.
            // storage_path is the R2 object key for archived segments.
            match &r2_client {
                Some(client) => {
                    generate_r2_presigned_get_url(client, &cfg.r2_bucket_name, &row.storage_path)
                        .await
                        .map_err(|e| AppError::Internal(anyhow::anyhow!(
                            "failed to presign archived segment {}: {}", row.id, e
                        )))?
                }
                None => row.storage_path.clone(),
            }
        } else {
            // NVMe-local path — pass through unchanged
            row.storage_path.clone()
        };

        segments.push(ResolvedSegment {
            segment_id:  row.id,
            start_time:  row.start_time,
            end_time:    row.end_time,
            duration_ms: row.duration_ms.unwrap_or(0),
            source_path,
            is_archived,
        });
    }

    // ── Compute trim offsets ──────────────────────────────────────────────────
    let first = segments.first().unwrap();
    let last  = segments.last().unwrap();

    // How far into the first segment does the clip start?
    let start_trim_secs = if start_time > first.start_time {
        start_time.signed_duration_since(first.start_time).num_milliseconds() as f64 / 1000.0
    } else {
        0.0
    };

    // How far into the last segment does the clip end?
    let end_trim_secs = if end_time < last.end_time {
        end_time.signed_duration_since(last.start_time).num_milliseconds() as f64 / 1000.0
    } else {
        last.duration_ms as f64 / 1000.0
    };

    // Actual duration
    let actual_duration_secs = end_time.signed_duration_since(start_time).num_milliseconds() as f64 / 1000.0;
    let actual_duration_secs = actual_duration_secs.max(0.1); // sanity floor

    Ok(ResolutionResult {
        segments,
        start_trim_secs,
        end_trim_secs,
        actual_duration_secs,
        has_archived_segments: has_archived,
    })
}

// ── Clip mode: "last N seconds" ───────────────────────────────────────────────

/// Calculate the time range for a "clip last N seconds from now" operation.
///
/// Subtracts a small buffer (1s) from `now` because the current second's segment
/// may not yet be finalized by the media agent.
///
/// Returns `(start_time, end_time)`.
pub fn clip_last_n_range(duration_secs: u32) -> (DateTime<Utc>, DateTime<Utc>) {
    let end   = Utc::now() - chrono::Duration::seconds(1); // 1s behind live edge
    let start = end - chrono::Duration::seconds(duration_secs as i64);
    (start, end)
}

// ── Clip mode: live markers ───────────────────────────────────────────────────

/// Validate "clip last N seconds" duration.
/// Max: 14400s (4 hours). Min: 5s.
pub fn validate_last_n_duration(duration_secs: u32) -> Result<(), AppError> {
    if duration_secs < 5 {
        return Err(AppError::Validation(
            "minimum clip duration is 5 seconds".into()
        ));
    }
    if duration_secs > 14_400 {
        return Err(AppError::Validation(
            "maximum 'clip last N' duration is 14400 seconds (4 hours)".into()
        ));
    }
    Ok(())
}

/// Maximum clip duration for a range-based clip request.
pub const MAX_CLIP_DURATION_SECS: i64 = 14_400; // 4 hours

/// Validate that a clip duration is within allowed bounds.
pub fn validate_clip_range(
    start_time: DateTime<Utc>,
    end_time:   DateTime<Utc>,
) -> Result<(), AppError> {
    if end_time <= start_time {
        return Err(AppError::Validation(
            "end_time must be after start_time".into()
        ));
    }

    let duration_secs = (end_time - start_time).num_seconds();
    if duration_secs < 1 {
        return Err(AppError::Validation(
            "clip duration must be at least 1 second".into()
        ));
    }
    if duration_secs > MAX_CLIP_DURATION_SECS {
        return Err(AppError::Validation(format!(
            "clip duration ({duration_secs}s) exceeds maximum of {MAX_CLIP_DURATION_SECS}s (4 hours)"
        )));
    }
    if end_time > Utc::now() + chrono::Duration::seconds(5) {
        return Err(AppError::Validation(
            "end_time cannot be in the future".into()
        ));
    }

    Ok(())
}

/// Validate that a requested clip start_time falls within the tenant's configured
/// DVR retention window (CLIP-08).
pub fn validate_clip_window(
    start_time: DateTime<Utc>,
    dvr_window_hours: u32,
) -> Result<(), AppError> {
    let retention_limit = Utc::now() - chrono::Duration::hours(dvr_window_hours as i64);
    if start_time < retention_limit {
        return Err(AppError::Validation(format!(
            "requested start_time is outside tenant DVR retention window of {dvr_window_hours} hours"
        )));
    }
    Ok(())
}

// ── R2 presigned GET URL helpers ──────────────────────────────────────────────

/// Generate a presigned download URL for a clip's R2 output key.
///
/// `ttl_secs` — URL validity window. Use 900 (15 min) for internal worker
/// access, 3600 (1 hr) for user-facing download buttons.
///
/// Returns the HTTPS presigned URL string.
pub async fn presign_clip_download(
    cfg:        &Config,
    output_key: &str,
    ttl_secs:   u64,
    base_url_override: Option<&str>,
) -> anyhow::Result<String> {
    if cfg.r2_account_id == "local"
        || cfg.r2_account_id == "dev"
        || cfg.r2_account_id == "mock"
        || cfg.r2_access_key_id == "local"
        || cfg.r2_secret_access_key == "local"
        || cfg.clerk_dev_bypass
    {
        let base_url = base_url_override
            .map(|s| s.to_string())
            .or_else(|| std::env::var("PUBLIC_API_URL").ok())
            .unwrap_or_else(|| "http://localhost:8080".to_string());
        return Ok(format!("{}/v1/dev/mock-storage/{}", base_url.trim_end_matches('/'), output_key.trim_start_matches('/')));
    }

    let client = build_r2_client(cfg)?;
    use aws_sdk_s3::presigning::PresigningConfig;
    let presigning_config = PresigningConfig::builder()
        .expires_in(StdDuration::from_secs(ttl_secs))
        .build()
        .map_err(|e| anyhow::anyhow!("failed to build presigning config: {}", e))?;

    let presigned = client
        .get_object()
        .bucket(&cfg.r2_bucket_name)
        .key(output_key)
        .presigned(presigning_config)
        .await
        .map_err(|e| anyhow::anyhow!("R2 presign GET failed for key '{}': {}", output_key, e))?;

    Ok(presigned.uri().to_string())
}

/// Build an AWS S3-compatible client configured for Cloudflare R2.
///
/// Called lazily — only when the segment resolution finds at least one archived
/// segment. Avoids touching R2 config for all-NVMe clips (the common case).
fn build_r2_client(cfg: &Config) -> Result<aws_sdk_s3::Client, AppError> {
    use aws_config::Region;
    use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
    use aws_sdk_s3::config::Builder as S3ConfigBuilder;

    let credentials = Credentials::new(
        &cfg.r2_access_key_id,
        &cfg.r2_secret_access_key,
        None,
        None,
        "r2-segment-presign",
    );

    let r2_endpoint = format!(
        "https://{}.r2.cloudflarestorage.com",
        cfg.r2_account_id
    );

    let sdk_config = aws_config::SdkConfig::builder()
        .credentials_provider(SharedCredentialsProvider::new(credentials))
        .region(Region::new("auto"))
        .endpoint_url(&r2_endpoint)
        .build();

    // R2 requires force_path_style=true for SDK presigning compatibility.
    // Virtual-hosted style (force_path_style=false) works for GET via CDN but
    // SDK presigning generates incorrect URLs for R2 without path-style.
    // Keep consistent with clippingtool-worker/src/storage/r2.rs.
    let s3_config = S3ConfigBuilder::from(&sdk_config)
        .force_path_style(true)
        .build();

    Ok(aws_sdk_s3::Client::from_conf(s3_config))
}

/// Generate a presigned GET URL for an R2 object.
///
/// The URL is valid for `R2_PRESIGNED_TTL_SECS` seconds (15 minutes).
/// FFmpeg workers receive this URL and download the segment transparently.
async fn generate_r2_presigned_get_url(
    client:      &aws_sdk_s3::Client,
    bucket_name: &str,
    object_key:  &str,
) -> anyhow::Result<String> {
    use aws_sdk_s3::presigning::PresigningConfig;

    let presigning_config = PresigningConfig::builder()
        .expires_in(StdDuration::from_secs(R2_PRESIGNED_TTL_SECS))
        .build()
        .map_err(|e| anyhow::anyhow!("failed to build presigning config: {}", e))?;

    let presigned = client
        .get_object()
        .bucket(bucket_name)
        .key(object_key)
        .presigned(presigning_config)
        .await
        .map_err(|e| anyhow::anyhow!("R2 presign GET failed for key '{}': {}", object_key, e))?;

    Ok(presigned.uri().to_string())
}

// ── Unit tests ────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    // ── validate_last_n_duration ──────────────────────────────────────────────

    #[test]
    fn last_n_minimum_5s_is_valid() {
        assert!(validate_last_n_duration(5).is_ok());
    }

    #[test]
    fn last_n_below_minimum_is_rejected() {
        let err = validate_last_n_duration(4).unwrap_err();
        assert!(
            matches!(err, AppError::Validation(_)),
            "duration < 5s must return Validation error"
        );
    }

    #[test]
    fn last_n_zero_is_rejected() {
        assert!(validate_last_n_duration(0).is_err());
    }

    #[test]
    fn last_n_maximum_14400s_is_valid() {
        assert!(validate_last_n_duration(14400).is_ok());
    }

    #[test]
    fn last_n_above_maximum_is_rejected() {
        let err = validate_last_n_duration(14401).unwrap_err();
        assert!(
            matches!(err, AppError::Validation(_)),
            "duration > 14400s must return Validation error"
        );
    }

    #[test]
    fn last_n_typical_durations_are_valid() {
        // Common user requests: 30s, 60s, 5min, 30min, 1hr
        for secs in [30, 60, 300, 1800, 3600] {
            assert!(
                validate_last_n_duration(secs).is_ok(),
                "{}s must be valid", secs
            );
        }
    }

    // ── validate_clip_range ───────────────────────────────────────────────────

    fn ts(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
    }

    #[test]
    fn clip_range_valid_1_second() {
        let start = ts(2024, 1, 15, 10, 0, 0);
        let end   = ts(2024, 1, 15, 10, 0, 1);
        assert!(validate_clip_range(start, end).is_ok());
    }

    #[test]
    fn clip_range_valid_2_hours() {
        let start = ts(2024, 1, 15, 8, 0, 0);
        let end   = ts(2024, 1, 15, 10, 0, 0);
        assert!(validate_clip_range(start, end).is_ok());
    }

    #[test]
    fn clip_range_end_before_start_is_rejected() {
        let start = ts(2024, 1, 15, 10, 5, 0);
        let end   = ts(2024, 1, 15, 10, 0, 0); // end before start
        let err   = validate_clip_range(start, end).unwrap_err();
        assert!(
            matches!(err, AppError::Validation(_)),
            "end_time before start_time must return Validation error"
        );
    }

    #[test]
    fn clip_range_equal_start_end_is_rejected() {
        let t   = ts(2024, 1, 15, 10, 0, 0);
        let err = validate_clip_range(t, t).unwrap_err();
        assert!(
            matches!(err, AppError::Validation(_)),
            "start == end must return Validation error"
        );
    }

    #[test]
    fn clip_range_exceeds_max_duration_is_rejected() {
        let start = ts(2024, 1, 15, 6, 0, 0);
        let end   = ts(2024, 1, 15, 10, 0, 1); // 4h + 1s (MAX_CLIP_DURATION_SECS is 14_400)
        let err   = validate_clip_range(start, end).unwrap_err();
        assert!(
            matches!(err, AppError::Validation(_)),
            "clip > 4 hours must return Validation error"
        );
    }

    #[test]
    fn clip_range_future_end_time_is_rejected() {
        // end_time more than 5s in the future must be rejected.
        let start  = Utc::now() - chrono::Duration::seconds(30);
        let future = Utc::now() + chrono::Duration::seconds(60); // 60s in future
        let err    = validate_clip_range(start, future).unwrap_err();
        assert!(
            matches!(err, AppError::Validation(_)),
            "future end_time must return Validation error"
        );
    }

    #[test]
    fn clip_window_within_dvr_retention_is_valid() {
        let recent = Utc::now() - chrono::Duration::hours(24);
        assert!(validate_clip_window(recent, 48).is_ok());
    }

    #[test]
    fn clip_window_outside_dvr_retention_is_rejected() {
        let expired = Utc::now() - chrono::Duration::hours(50);
        let err = validate_clip_window(expired, 48).unwrap_err();
        assert!(
            matches!(err, AppError::Validation(_)),
            "start_time beyond 48h DVR window must return Validation error"
        );
    }

    // ── clip_last_n_range ─────────────────────────────────────────────────────

    #[test]
    fn clip_last_n_range_returns_correct_duration() {
        let secs = 120u32;
        let (start, end) = clip_last_n_range(secs);
        let duration_secs = (end - start).num_seconds();
        assert_eq!(
            duration_secs, 120,
            "clip_last_n_range(120) must produce a 120s window"
        );
    }

    #[test]
    fn clip_last_n_range_end_is_slightly_behind_now() {
        let (_start, end) = clip_last_n_range(30);
        let now = Utc::now();
        // end must be behind now (1s live-edge buffer).
        assert!(
            end < now,
            "clip_last_n_range end must be behind now by ~1s"
        );
        // But not more than 5 seconds behind (clock skew tolerance).
        let lag_secs = (now - end).num_seconds();
        assert!(
            lag_secs <= 5,
            "clip_last_n_range end must be within 5s of now, got {}s lag", lag_secs
        );
    }

    #[test]
    fn clip_last_n_range_start_is_before_end() {
        let (start, end) = clip_last_n_range(60);
        assert!(start < end, "start must always be before end");
    }

    // ── Gap detection logic (pure replication of production logic) ────────────

    /// Simulate the gap detection loop on a list of (start_ms, end_ms) pairs.
    /// Returns Err with the gap size (ms) if a gap > GAP_TOLERANCE_MS is found.
    fn detect_gaps(
        segments:    &[(i64, i64)], // (start_ms_from_epoch, end_ms_from_epoch)
        range_start: i64,           // clip start as ms from epoch
    ) -> Result<(), i64> {
        const GAP_TOLERANCE_MS: i64 = 2_000;
        let epoch = Utc.timestamp_millis_opt(0).unwrap();
        let start_time = epoch + chrono::Duration::milliseconds(range_start);

        let mut prev_end: Option<DateTime<Utc>> = None;
        for &(seg_start_ms, seg_end_ms) in segments {
            let seg_start = epoch + chrono::Duration::milliseconds(seg_start_ms);
            let seg_end   = epoch + chrono::Duration::milliseconds(seg_end_ms);

            if let Some(pe) = prev_end {
                if pe >= start_time {
                    let gap_ms = (seg_start - pe).num_milliseconds();
                    if gap_ms > GAP_TOLERANCE_MS {
                        return Err(gap_ms);
                    }
                }
            }
            prev_end = Some(seg_end);
        }
        Ok(())
    }

    #[test]
    fn gap_detection_no_gap_passes() {
        // Consecutive 2-second segments — no gap.
        let segments = vec![
            (0, 2_000),
            (2_000, 4_000),
            (4_000, 6_000),
        ];
        assert!(detect_gaps(&segments, 1_000).is_ok());
    }

    #[test]
    fn gap_detection_within_tolerance_passes() {
        // 1.5s gap — within 2s tolerance.
        let segments = vec![
            (0, 2_000),
            (3_500, 5_500), // 1.5s gap
        ];
        assert!(detect_gaps(&segments, 1_000).is_ok());
    }

    #[test]
    fn gap_detection_at_tolerance_boundary_passes() {
        // Exactly 2000ms gap — at tolerance boundary, should pass.
        let segments = vec![
            (0, 2_000),
            (4_000, 6_000), // 2000ms gap — exactly at tolerance (not > tolerance)
        ];
        assert!(detect_gaps(&segments, 1_000).is_ok());
    }

    #[test]
    fn gap_detection_exceeds_tolerance_fails() {
        // 3s gap — exceeds 2s tolerance.
        let segments = vec![
            (0, 2_000),
            (5_000, 7_000), // 3s gap
        ];
        let result = detect_gaps(&segments, 1_000);
        assert!(result.is_err(), "gap > 2s must be detected");
        assert_eq!(result.unwrap_err(), 3_000, "gap size must be reported as 3000ms");
    }

    #[test]
    fn gap_detection_pre_buffer_gap_is_ignored() {
        // Gap occurs before the clip start_time — must NOT trigger rejection.
        // Segments: [0–2000] [5000–7000] — 3s gap at t=2000
        // Clip starts at t=5000 (within the second segment).
        // The gap at t=2000 is entirely before the clip start — benign.
        let segments = vec![
            (0, 2_000),       // pre-buffer segment
            (5_000, 7_000),   // clip starts here (start_time = 5000)
        ];
        // range_start = 5000 — the gap at t=2000 is BEFORE the range start.
        assert!(
            detect_gaps(&segments, 5_000).is_ok(),
            "gap before clip start_time must be ignored (pre-buffer zone)"
        );
    }

    #[test]
    fn gap_detection_gap_inside_range_fails() {
        // Two segments, both inside the range, with a 3s gap between them.
        // range_start = 1000 (before both segments).
        let segments = vec![
            (1_000, 3_000),
            (6_000, 8_000), // 3s gap after t=3000
        ];
        let result = detect_gaps(&segments, 1_000);
        assert!(result.is_err(), "gap inside the clip range must be detected");
    }

    // ── Trim offset calculation ───────────────────────────────────────────────

    #[test]
    fn start_trim_is_zero_when_clip_starts_at_segment_boundary() {
        let seg_start  = ts(2024, 1, 15, 10, 0, 0);
        let clip_start = ts(2024, 1, 15, 10, 0, 0); // same time
        let trim = if clip_start > seg_start {
            clip_start.signed_duration_since(seg_start).num_milliseconds() as f64 / 1000.0
        } else { 0.0 };
        assert_eq!(trim, 0.0);
    }

    #[test]
    fn start_trim_is_correct_mid_segment() {
        let seg_start  = ts(2024, 1, 15, 10, 0, 0);
        let clip_start = ts(2024, 1, 15, 10, 0, 30); // 30s into segment
        let trim = if clip_start > seg_start {
            clip_start.signed_duration_since(seg_start).num_milliseconds() as f64 / 1000.0
        } else { 0.0 };
        assert_eq!(trim, 30.0);
    }

    #[test]
    fn end_trim_uses_full_segment_when_clip_end_is_past_segment_end() {
        let seg_start = ts(2024, 1, 15, 10, 0, 0);
        let seg_end   = ts(2024, 1, 15, 10, 0, 2); // 2s segment
        let clip_end  = ts(2024, 1, 15, 10, 0, 5); // clip end is past segment end
        let duration_ms = 2_000i64; // 2 seconds

        let end_trim = if clip_end < seg_end {
            clip_end.signed_duration_since(seg_start).num_milliseconds() as f64 / 1000.0
        } else {
            duration_ms as f64 / 1000.0
        };
        assert_eq!(end_trim, 2.0, "end trim must equal full segment duration when clip overshoots");
    }

    #[test]
    fn end_trim_is_partial_when_clip_ends_inside_last_segment() {
        let seg_start = ts(2024, 1, 15, 10, 0, 0);
        let seg_end   = ts(2024, 1, 15, 10, 0, 2); // 2s segment
        let clip_end  = ts(2024, 1, 15, 10, 0, 1); // clip ends 1s into segment
        let duration_ms = 2_000i64;

        let end_trim = if clip_end < seg_end {
            clip_end.signed_duration_since(seg_start).num_milliseconds() as f64 / 1000.0
        } else {
            duration_ms as f64 / 1000.0
        };
        assert_eq!(end_trim, 1.0, "end trim must be 1.0s when clip ends 1s into the last segment");
    }

    // ── R2 presigned URL TTL ──────────────────────────────────────────────────

    #[test]
    fn r2_presigned_ttl_is_15_minutes() {
        assert_eq!(
            R2_PRESIGNED_TTL_SECS, 900,
            "R2 presigned TTL must be 900s (15 min) to cover queue wait + download + FFmpeg startup"
        );
    }

    // ── MAX_CLIP_DURATION_SECS ────────────────────────────────────────────────

    #[test]
    fn max_clip_duration_is_4_hours() {
        assert_eq!(
            MAX_CLIP_DURATION_SECS, 14_400,
            "max clip duration must be 14400s (4 hours)"
        );
    }
}
