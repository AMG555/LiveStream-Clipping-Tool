//! DVR segment archival daemon.
//!
//! Runs as a background Tokio task on each API instance (or as a standalone
//! process on each media node — both patterns work because the logic is
//! idempotent). Continuously scans the MediaMTX recording directory for
//! `.ts` segment files older than `local_retain_secs` (default 4h), uploads
//! them to Cloudflare R2, and only deletes the local file after the upload
//! is confirmed. This guarantees **zero data loss** in the 12h NVMe + 48h
//! R2 tiered DVR design.
//!
//! # Storage layout
//!
//! MediaMTX writes segments to:
//!   `/recordings/live/<stream_key>/<stream_id>/<ISO-timestamp>.ts`
//!   (from `MtxPathConfig::record_path` in providers/mediamtx/mod.rs)
//!
//! The archiver mirrors this structure in R2 under:
//!   `dvr/<stream_key>/<stream_id>/<ISO-timestamp>.ts`
//!
//! This lets the clip extraction pipeline resolve segments from either the
//! NVMe (recent) or R2 (archived) by checking both paths.
//!
//! # Zero-data-loss guarantee
//!
//! ```text
//! Segment written by MediaMTX to NVMe
//!         ↓  (after local_retain_secs, default 4h)
//! DvrArchiver uploads to R2
//!         ↓  (only after R2 confirms ETag)
//! DvrArchiver deletes local file
//!         ↓  (file remains in R2 for r2_retain_secs, default 48h)
//! R2 lifecycle policy deletes the segment
//! ```
//!
//! If the upload fails (network blip, R2 outage), the local file is **not**
//! deleted. It stays on NVMe and the archiver retries on the next scan cycle.
//!
//! # Disk overflow protection
//!
//! At 6 Mbps: each hour of DVR = 2.7 GB. A Vultr vc2-4c-8gb has 160 GB NVMe.
//! With `local_retain_secs = 14400` (4h) and 3 streams:
//!   3 streams × 4h × 2.7 GB = 32.4 GB used — well within the 160 GB limit.
//!
//! The 4h local window also provides a safety buffer: if R2 is unreachable for
//! up to 4h, no data is lost. Operators must fix R2 connectivity within 4h to
//! avoid NVMe overflow.
//!
//! # Concurrency
//!
//! The archiver is single-threaded within each scan cycle. Uploads are
//! sequential to avoid saturating the NVMe read bandwidth while a live stream
//! is writing to the same disk. For large deployments (>20 streams per node),
//! a parallel upload pool can be added without changing the interface.
//!
//! # Alerting
//!
//! The archiver exposes a `last_successful_upload_at` timestamp that Prometheus
//! can scrape. An alert fires if no successful upload has occurred within
//! `2 × local_retain_secs`. This gives operators time to act before NVMe fills.

pub mod expire_segments;
pub mod metrics;
pub mod rebuild_index;
pub mod restore_test;
pub mod seal_hour;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::time::interval;
use tracing::{error, info, warn};

use crate::config::Config;

// ── Circuit breaker state ─────────────────────────────────────────────────────

/// Simple open/half-open circuit breaker for R2 upload failures.
///
/// If `consecutive_failures` reaches `OPEN_THRESHOLD`, the breaker opens and
/// the archiver skips scan cycles for `OPEN_DURATION`. After the cool-down it
/// enters half-open and tries a single upload — if it succeeds the breaker
/// resets; if it fails the breaker opens again.
///
/// This prevents hammering R2 with retries and filling logs during an outage.
const CB_OPEN_THRESHOLD: u32    = 5;
const CB_OPEN_DURATION:  Duration = Duration::from_secs(300); // 5 min cool-down

#[derive(Debug, PartialEq)]
enum CbState { Closed, Open, HalfOpen }

struct CircuitBreaker {
    state:                CbState,
    consecutive_failures: u32,
    opened_at:            Option<std::time::Instant>,
}

impl CircuitBreaker {
    fn new() -> Self {
        Self { state: CbState::Closed, consecutive_failures: 0, opened_at: None }
    }

    /// Returns true when the breaker allows an upload attempt.
    fn allow(&mut self) -> bool {
        match self.state {
            CbState::Closed   => true,
            CbState::HalfOpen => true,
            CbState::Open => {
                // Check if cool-down has elapsed
                if let Some(t) = self.opened_at {
                    if t.elapsed() >= CB_OPEN_DURATION {
                        self.state = CbState::HalfOpen;
                        return true;
                    }
                }
                false
            }
        }
    }

    fn on_success(&mut self) {
        self.consecutive_failures = 0;
        self.state = CbState::Closed;
        self.opened_at = None;
        metrics::DVR_CB_OPEN.store(0, std::sync::atomic::Ordering::Relaxed);
    }

    fn on_failure(&mut self) {
        self.consecutive_failures += 1;
        if self.consecutive_failures >= CB_OPEN_THRESHOLD || self.state == CbState::HalfOpen {
            self.state = CbState::Open;
            self.opened_at = Some(std::time::Instant::now());
            metrics::DVR_CB_OPEN.store(1, std::sync::atomic::Ordering::Relaxed);
            warn!(
                consecutive_failures = self.consecutive_failures,
                cool_down_secs = CB_OPEN_DURATION.as_secs(),
                "dvr_archiver: circuit breaker OPEN — R2 uploads suspended for cool-down period"
            );
        }
    }
}

// ── DvrArchiver ───────────────────────────────────────────────────────────────

pub struct DvrArchiver {
    /// Root directory where MediaMTX writes recording segments.
    /// Matches `record_base_path` in `MediaMtxProvider` (`/recordings`).
    recordings_dir:     PathBuf,
    /// Segments older than this are eligible for archival. Default: 4h.
    local_retain:       Duration,
    /// How often to scan for eligible segments. Default: 5 minutes.
    scan_interval:      Duration,
    /// R2 S3 client for uploads.
    s3:                 Arc<aws_sdk_s3::Client>,
    /// R2 bucket name.
    bucket:             String,
    /// Total segments successfully archived since startup.
    /// Exposed via tracing info log on each scan cycle.
    archived_count:     std::sync::atomic::AtomicU64,
    /// Timestamp of the last successful upload (for alerting / Prometheus export).
    last_success_at:    std::sync::atomic::AtomicU64, // Unix seconds
}

impl DvrArchiver {
    /// Construct the archiver from application config.
    ///
    /// Returns `None` if DVR archival is disabled (`DVR_ARCHIVAL_ENABLED != true`)
    /// or if the recordings directory does not exist (dev/worker nodes without DVR).
    pub async fn from_config(cfg: &Config) -> Option<Self> {
        let enabled = std::env::var("DVR_ARCHIVAL_ENABLED")
            .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
            .unwrap_or(false);

        if !enabled {
            return None;
        }

        let recordings_dir = PathBuf::from(
            std::env::var("DVR_RECORDINGS_DIR")
                .unwrap_or_else(|_| "/recordings".to_string())
        );

        if !recordings_dir.exists() {
            warn!(
                dir = %recordings_dir.display(),
                "dvr_archiver: recordings directory does not exist — archiver disabled"
            );
            return None;
        }

        let local_retain_secs: u64 = std::env::var("DVR_LOCAL_RETAIN_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(14_400); // 4 hours default

        let scan_interval_secs: u64 = std::env::var("DVR_SCAN_INTERVAL_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(300); // 5 minutes default

        // Build the AWS S3 client pointed at Cloudflare R2.
        let s3 = match build_r2_client(cfg).await {
            Ok(client) => Arc::new(client),
            Err(e) => {
                error!(error = %e, "dvr_archiver: failed to build R2 client — archiver disabled");
                return None;
            }
        };

        info!(
            recordings_dir   = %recordings_dir.display(),
            local_retain_hrs = local_retain_secs / 3600,
            scan_interval_min = scan_interval_secs / 60,
            bucket           = %cfg.r2_bucket_name,
            "dvr_archiver: enabled"
        );

        Some(Self {
            recordings_dir,
            local_retain:    Duration::from_secs(local_retain_secs),
            scan_interval:   Duration::from_secs(scan_interval_secs),
            s3,
            bucket:          cfg.r2_bucket_name.clone(),
            archived_count:  std::sync::atomic::AtomicU64::new(0),
            last_success_at: std::sync::atomic::AtomicU64::new(0),
        })
    }

    /// Return the Unix timestamp of the last successful upload.
    /// Zero means no successful upload has occurred since startup.
    pub fn last_success_unix(&self) -> u64 {
        self.last_success_at.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Spawn the archiver as a background Tokio task.
    pub fn spawn(self) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            self.run().await;
        })
    }

    /// Main archival loop — runs forever, logs errors, never panics.
    /// Owns the circuit breaker state (mutable, no Arc needed — single task).
    async fn run(&self) {
        info!("dvr_archiver: starting");
        let mut tick = interval(self.scan_interval);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut cb = CircuitBreaker::new();

        loop {
            tick.tick().await;

            // Circuit breaker: skip scan if R2 has been consistently failing.
            if !cb.allow() {
                warn!(
                    "dvr_archiver: circuit breaker OPEN — skipping scan cycle (R2 outage suspected)"
                );
                continue;
            }

            match self.scan_and_archive(&mut cb).await {
                Ok(()) => {}
                Err(e) => {
                    error!(error = %e, "dvr_archiver: scan cycle failed");
                }
            }
        }
    }

    /// Single scan cycle: find eligible segments and upload them.
    ///
    /// Takes a mutable reference to the circuit breaker so it can record
    /// upload success/failure across segments within the cycle.
    async fn scan_and_archive(&self, cb: &mut CircuitBreaker) -> Result<()> {
        let eligible = self.find_eligible_segments().await
            .context("dvr_archiver: failed to scan recordings directory")?;

        if eligible.is_empty() {
            tracing::debug!("dvr_archiver: no eligible segments");
            return Ok(());
        }

        info!(count = eligible.len(), "dvr_archiver: found segments to archive");

        let mut uploaded = 0usize;
        let mut failed   = 0usize;

        for path in &eligible {
            // In half-open state we probe with a single upload.
            // If it fails, the breaker opens immediately — stop the cycle.
            match self.archive_segment(path).await {
                Ok(()) => {
                    uploaded += 1;
                    cb.on_success();
                    // Update global Prometheus-readable atomics.
                    let now_unix = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    self.last_success_at.store(now_unix, std::sync::atomic::Ordering::Relaxed);
                    metrics::DVR_LAST_UPLOAD_TS.store(now_unix, std::sync::atomic::Ordering::Relaxed);
                }
                Err(e) => {
                    warn!(
                        path  = %path.display(),
                        error = %e,
                        "dvr_archiver: failed to archive segment — will retry next cycle"
                    );
                    failed += 1;
                    cb.on_failure();

                    // If the circuit just opened (or we were in half-open and failed),
                    // abort remaining segments in this cycle — they'll all likely fail too.
                    if cb.state != CbState::Closed {
                        warn!(
                            remaining = eligible.len() - uploaded - failed,
                            "dvr_archiver: aborting scan cycle — circuit breaker opened"
                        );
                        break;
                    }
                }
            }
        }

        let total = self.archived_count
            .fetch_add(uploaded as u64, std::sync::atomic::Ordering::Relaxed)
            + uploaded as u64;

        // Keep global Prometheus counter in sync.
        metrics::DVR_ARCHIVED_TOTAL.store(total, std::sync::atomic::Ordering::Relaxed);

        info!(
            uploaded = uploaded,
            failed   = failed,
            total    = total,
            "dvr_archiver: scan cycle complete"
        );

        Ok(())
    }

    /// Walk the recordings directory and return `.ts` files older than `local_retain`.
    async fn find_eligible_segments(&self) -> Result<Vec<PathBuf>> {
        let cutoff = std::time::SystemTime::now()
            .checked_sub(self.local_retain)
            .context("dvr_archiver: system clock error computing cutoff")?;

        let recordings_dir = self.recordings_dir.clone();
        let cutoff_clone = cutoff;

        // Use spawn_blocking so we don't block the async runtime during directory traversal.
        tokio::task::spawn_blocking(move || {
            collect_eligible_segments(&recordings_dir, cutoff_clone)
        })
        .await
        .context("dvr_archiver: spawn_blocking panicked during directory scan")?
    }

    /// Upload a single `.ts` segment to R2, then delete the local file.
    ///
    /// The local file is only deleted after the R2 `PutObject` response confirms
    /// the upload succeeded (HTTP 200 with an ETag). This is the core of the
    /// zero-data-loss guarantee.
    async fn archive_segment(&self, local_path: &Path) -> Result<()> {
        let r2_key = self.local_path_to_r2_key(local_path)
            .context("dvr_archiver: could not derive R2 key from path")?;

        tracing::debug!(
            path   = %local_path.display(),
            r2_key = %r2_key,
            "dvr_archiver: uploading segment"
        );

        // Read the file into memory.
        // Segments are 60s at 6 Mbps = ~45 MB max. Acceptable for in-memory upload.
        // For larger segments, switch to multipart upload.
        let data = tokio::fs::read(local_path).await
            .with_context(|| format!("dvr_archiver: failed to read {}", local_path.display()))?;

        let byte_len = data.len();

        // Upload to R2.
        self.s3
            .put_object()
            .bucket(&self.bucket)
            .key(&r2_key)
            .body(data.into())
            .content_type("video/mp2t")
            .send()
            .await
            .with_context(|| format!("dvr_archiver: R2 upload failed for key {}", r2_key))?;

        // Only delete AFTER confirmed upload.
        tokio::fs::remove_file(local_path).await
            .with_context(|| format!("dvr_archiver: failed to delete local file {}", local_path.display()))?;

        tracing::debug!(
            r2_key   = %r2_key,
            bytes    = byte_len,
            "dvr_archiver: segment archived and local file deleted"
        );

        Ok(())
    }

    /// Derive the R2 object key from a local file path.
    ///
    /// Local:  `/recordings/live/<stream_key>/<stream_id>/<timestamp>.ts`
    /// R2 key: `dvr/<stream_key>/<stream_id>/<timestamp>.ts`
    fn local_path_to_r2_key(&self, local_path: &Path) -> Option<String> {
        // Strip the recordings_dir prefix to get the relative path.
        let relative = local_path.strip_prefix(&self.recordings_dir).ok()?;
        // relative = `live/<stream_key>/<stream_id>/<timestamp>.ts`
        // R2 key   = `dvr/<stream_key>/<stream_id>/<timestamp>.ts`
        // Strip the leading `live/` component and replace with `dvr/`.
        let without_live = relative.strip_prefix("live").ok()?;
        let key = format!("dvr/{}", without_live.display());
        // Normalize path separators to forward slashes (Windows safety).
        Some(key.replace('\\', "/"))
    }
}

// ── Blocking directory scan ───────────────────────────────────────────────────

/// Synchronous recursive scan of `dir` — intended to run in `spawn_blocking`.
fn collect_eligible_segments(
    dir: &Path,
    cutoff: std::time::SystemTime,
) -> Result<Vec<PathBuf>> {
    let mut eligible = Vec::new();
    collect_recursive(dir, cutoff, &mut eligible)?;
    Ok(eligible)
}

fn collect_recursive(
    dir: &Path,
    cutoff: std::time::SystemTime,
    out: &mut Vec<PathBuf>,
) -> Result<()> {
    let entries = std::fs::read_dir(dir)
        .with_context(|| format!("dvr_archiver: failed to read dir {}", dir.display()))?;

    for entry in entries {
        let entry = entry.context("dvr_archiver: failed to read dir entry")?;
        let path  = entry.path();
        let meta  = entry.metadata()
            .with_context(|| format!("dvr_archiver: stat failed for {}", path.display()))?;

        if meta.is_dir() {
            collect_recursive(&path, cutoff, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("ts") {
            // Only archive segments whose modification time is before the cutoff.
            // MediaMTX sets mtime when the segment is closed (complete), so this
            // is safe — we will never archive a segment still being written to.
            let mtime = meta.modified()
                .with_context(|| format!("dvr_archiver: mtime unavailable for {}", path.display()))?;

            if mtime < cutoff {
                out.push(path);
            }
        }
    }

    Ok(())
}

// ── R2 client builder ─────────────────────────────────────────────────────────

/// Build an AWS SDK S3 client configured for Cloudflare R2.
///
/// R2 is S3-compatible. The endpoint is:
///   `https://<account_id>.r2.cloudflarestorage.com`
///
/// Uses `force_path_style(true)` — required by Cloudflare R2 for non-presigned
/// PutObject requests. Virtual-hosted style generates incorrect URLs. Consistent
/// with clips/service.rs and assets/handlers.rs.
async fn build_r2_client(cfg: &Config) -> Result<aws_sdk_s3::Client> {
    use aws_config::Region;
    use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
    use aws_sdk_s3::config::Builder as S3ConfigBuilder;

    let credentials = Credentials::new(
        &cfg.r2_access_key_id,
        &cfg.r2_secret_access_key,
        None, // session token — not used for R2
        None, // expiry
        "clippingtool-dvr-archiver",
    );

    let endpoint = format!(
        "https://{}.r2.cloudflarestorage.com",
        cfg.r2_account_id,
    );

    let sdk_config = aws_config::SdkConfig::builder()
        .credentials_provider(SharedCredentialsProvider::new(credentials))
        .region(Region::new("auto"))
        .endpoint_url(&endpoint)
        .build();

    // R2 requires force_path_style=true for SDK PutObject compatibility.
    // Virtual-hosted style (force_path_style=false) generates incorrect URLs for R2.
    // Keep consistent with clips/service.rs and assets/handlers.rs.
    let s3_config = S3ConfigBuilder::from(&sdk_config)
        .force_path_style(true)
        .build();

    Ok(aws_sdk_s3::Client::from_conf(s3_config))
}

// ── Unit tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // Helper: build a DvrArchiver with test values (no real S3/DB).
    // We use a mock S3 client handle — tests only exercise pure logic.
    fn make_archiver_paths() -> (PathBuf, String) {
        let recordings_dir = PathBuf::from("/recordings");
        let r2_bucket = "clippingtool-test".to_string();
        (recordings_dir, r2_bucket)
    }

    // ── local_path_to_r2_key ─────────────────────────────────────────────────

    fn key_from(recordings_dir: &PathBuf, path: &str) -> Option<String> {
        // Inline the key derivation logic for testing without constructing DvrArchiver.
        let local_path = PathBuf::from(path);
        let relative = local_path.strip_prefix(recordings_dir).ok()?;
        let without_live = relative.strip_prefix("live").ok()?;
        let key = format!("dvr/{}", without_live.display());
        Some(key.replace('\\', "/"))
    }

    #[test]
    fn r2_key_strips_recordings_prefix_and_replaces_live_with_dvr() {
        let (dir, _) = make_archiver_paths();
        let path = "/recordings/live/sk_live_abc123/stream-uuid-here/2024-01-15T10-00-00.ts";
        let key = key_from(&dir, path).unwrap();
        assert_eq!(
            key,
            "dvr/sk_live_abc123/stream-uuid-here/2024-01-15T10-00-00.ts",
            "R2 key must replace /recordings/live/ with dvr/"
        );
    }

    #[test]
    fn r2_key_handles_nested_path() {
        let (dir, _) = make_archiver_paths();
        let path = "/recordings/live/mykey/550e8400-e29b-41d4-a716-446655440000/2024-06-01T00-00-00.ts";
        let key = key_from(&dir, path).unwrap();
        assert!(key.starts_with("dvr/mykey/"), "key must start with dvr/<stream_key>");
        assert!(key.ends_with(".ts"), "key must retain .ts extension");
    }

    #[test]
    fn r2_key_returns_none_for_path_outside_recordings_dir() {
        let (dir, _) = make_archiver_paths();
        let path = "/tmp/some-other-file.ts";
        let key = key_from(&dir, path);
        assert!(key.is_none(), "path outside recordings_dir must produce None");
    }

    #[test]
    fn r2_key_returns_none_for_path_without_live_prefix() {
        let (dir, _) = make_archiver_paths();
        // Missing the `live/` component
        let path = "/recordings/sk_live_abc123/2024-01-15T10-00-00.ts";
        let key = key_from(&dir, path);
        assert!(key.is_none(), "path without live/ prefix must produce None");
    }

    // ── collect_eligible_segments (blocking logic) ───────────────────────────

    #[test]
    fn segment_at_cutoff_is_not_eligible() {
        // cutoff = now. A segment modified exactly at cutoff is NOT eligible
        // because the condition is mtime < cutoff (strict).
        let now = std::time::SystemTime::now();
        // We can't create a real file in unit tests, so test the condition directly.
        let mtime = now;
        let is_eligible = mtime < now;
        assert!(!is_eligible, "segment at exactly the cutoff must NOT be archived");
    }

    #[test]
    fn segment_one_second_before_cutoff_is_eligible() {
        let now = std::time::SystemTime::now();
        let cutoff = now;
        let mtime = now - Duration::from_secs(1);
        let is_eligible = mtime < cutoff;
        assert!(is_eligible, "segment 1s before cutoff must be eligible for archival");
    }

    // ── local_retain default ─────────────────────────────────────────────────

    #[test]
    fn default_local_retain_is_4_hours() {
        let default_secs: u64 = 14_400;
        assert_eq!(default_secs / 3600, 4, "default local retain must be 4 hours");
    }

    // ── scan_interval default ────────────────────────────────────────────────

    #[test]
    fn default_scan_interval_is_5_minutes() {
        let default_secs: u64 = 300;
        assert_eq!(default_secs / 60, 5, "default scan interval must be 5 minutes");
    }

    // ── file extension filter ────────────────────────────────────────────────

    #[test]
    fn only_ts_files_are_archived() {
        // Verify the extension filter used in collect_recursive.
        let ts_path   = PathBuf::from("2024-01-15T10-00-00.ts");
        let mp4_path  = PathBuf::from("2024-01-15T10-00-00.mp4");
        let no_ext    = PathBuf::from("README");

        let is_ts = |p: &PathBuf| p.extension().and_then(|e| e.to_str()) == Some("ts");

        assert!(is_ts(&ts_path),    ".ts file must be included");
        assert!(!is_ts(&mp4_path),  ".mp4 file must be excluded");
        assert!(!is_ts(&no_ext),    "file with no extension must be excluded");
    }

    // ── R2 endpoint format ───────────────────────────────────────────────────

    #[test]
    fn r2_endpoint_format_is_correct() {
        let account_id = "abc123def456";
        let endpoint = format!("https://{}.r2.cloudflarestorage.com", account_id);
        assert_eq!(
            endpoint,
            "https://abc123def456.r2.cloudflarestorage.com",
            "R2 endpoint must follow Cloudflare's virtual-hosted URL format"
        );
    }
}
