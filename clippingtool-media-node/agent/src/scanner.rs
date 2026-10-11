//! Directory Scanner for Media Agent.
//!
//! Authoritative source of truth: scans NVMe recording directories periodically
//! (every 60s, or on-demand) to detect finalized .ts segment files and enqueue them
//! into the durable SQLite outbox if not already present.

use anyhow::Result;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{debug, error, info, warn};

use crate::outbox::{NewOutboxEntry, OutboxDb};
use crate::r2_uploader::R2Uploader;

/// Default age in seconds before considering a segment file closed and finalized.
const SEGMENT_SETTLE_AGE_SECS: u64 = 2;

#[derive(Debug, Clone)]
pub struct ScannerConfig {
    pub recording_dir: PathBuf,
    pub tenant_id: String,
    pub scan_interval: Duration,
    pub segment_duration_ms: i64,
    pub settle_age_secs: u64,
}

impl Default for ScannerConfig {
    fn default() -> Self {
        Self {
            recording_dir: PathBuf::from(
                std::env::var("RECORDING_PATH").unwrap_or_else(|_| "/mnt/nvme/recordings".into()),
            ),
            tenant_id: std::env::var("DEFAULT_TENANT_ID").unwrap_or_else(|_| "org_default".into()),
            scan_interval: Duration::from_secs(60),
            segment_duration_ms: 4000, // 4-second keyframe-aligned segments
            settle_age_secs: SEGMENT_SETTLE_AGE_SECS,
        }
    }
}

pub struct DirectoryScanner {
    config: ScannerConfig,
    outbox: OutboxDb,
}

impl DirectoryScanner {
    pub fn new(config: ScannerConfig, outbox: OutboxDb) -> Self {
        Self { config, outbox }
    }

    /// Perform a single reconciliation scan of the recording directory.
    pub fn scan_once(&self) -> Result<usize> {
        let root = &self.config.recording_dir;
        if !root.exists() {
            debug!("recording directory {:?} does not exist yet", root);
            return Ok(0);
        }

        let mut enqueued_count = 0;
        let read_dir = match std::fs::read_dir(root) {
            Ok(rd) => rd,
            Err(e) => {
                warn!("failed reading recording root {:?}: {}", root, e);
                return Ok(0);
            }
        };

        let now = SystemTime::now();

        // Layout: <recording_dir>/<stream_id>/<file>.ts
        for entry in read_dir.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let stream_id = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string();

                if stream_id.starts_with('.') {
                    continue;
                }

                if let Ok(stream_dir) = std::fs::read_dir(&path) {
                    for seg_entry in stream_dir.flatten() {
                        let seg_path = seg_entry.path();
                        if seg_path.extension().and_then(|s| s.to_str()) == Some("ts") {
                            if let Ok(metadata) = seg_path.metadata() {
                                // Check file age: must have settled to avoid partial writes
                                if let Ok(modified) = metadata.modified() {
                                    let age = now.duration_since(modified).unwrap_or_default();
                                    if age.as_secs() < self.config.settle_age_secs {
                                        continue; // Still being written by MediaMTX
                                    }
                                }

                                if self.process_file(&stream_id, &seg_path, metadata.len())? {
                                    enqueued_count += 1;
                                }
                            }
                        }
                    }
                }
            }
        }

        if enqueued_count > 0 {
            info!(enqueued = enqueued_count, "scanner reconciled new segments into outbox");
        }

        Ok(enqueued_count)
    }

    fn process_file(&self, stream_id: &str, path: &Path, file_size: u64) -> Result<bool> {
        let file_stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();

        let (start_epoch_ms, sequence_num) = parse_segment_name(file_stem);

        let object_key = R2Uploader::format_object_key(
            &self.config.tenant_id,
            stream_id,
            start_epoch_ms,
            sequence_num,
        );

        let new_entry = NewOutboxEntry {
            stream_id: stream_id.to_string(),
            file_path: path.to_string_lossy().to_string(),
            object_key,
            file_size_bytes: file_size,
            start_epoch_ms,
            duration_ms: self.config.segment_duration_ms,
            sequence_num,
        };

        let inserted = self.outbox.enqueue_segment(&new_entry)?;
        Ok(inserted.is_some())
    }

    /// Background loop running every `scan_interval`.
    pub async fn run_loop(self) {
        let mut interval = tokio::time::interval(self.config.scan_interval);
        loop {
            interval.tick().await;
            if let Err(e) = self.scan_once() {
                error!("error in directory scanner run: {}", e);
            }
        }
    }
}

/// Parse filename into (start_epoch_ms, seq).
/// Supports formats:
/// - `<epoch_ms>_<seq>`
/// - `segment_<seq>`
/// - `<epoch_ms>`
/// - `<seq>`
pub fn parse_segment_name(stem: &str) -> (i64, i64) {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;

    if let Some((p1, p2)) = stem.split_once('_') {
        if let (Ok(epoch), Ok(seq)) = (p1.parse::<i64>(), p2.parse::<i64>()) {
            return (epoch, seq);
        }
        if p1 == "segment" {
            if let Ok(seq) = p2.parse::<i64>() {
                return (now_ms, seq);
            }
        }
    }

    if let Ok(num) = stem.parse::<i64>() {
        if num > 1_000_000_000_000 {
            // Epoch ms timestamp
            return (num, 0);
        } else {
            // Sequence number
            return (now_ms, num);
        }
    }

    (now_ms, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_segment_name() {
        let (epoch, seq) = parse_segment_name("1700000000000_42");
        assert_eq!(epoch, 1700000000000);
        assert_eq!(seq, 42);

        let (_now, seq2) = parse_segment_name("segment_15");
        assert_eq!(seq2, 15);
    }

    #[test]
    fn test_scanner_reconciles_files() -> Result<()> {
        let temp_dir = tempfile::tempdir()?;
        let stream_dir = temp_dir.path().join("stream-abc");
        std::fs::create_dir_all(&stream_dir)?;

        let seg_path = stream_dir.join("1700000000000_1.ts");
        std::fs::write(&seg_path, b"dummy-ts-data")?;

        let db = OutboxDb::in_memory()?;
        let config = ScannerConfig {
            recording_dir: temp_dir.path().to_path_buf(),
            tenant_id: "tenant-1".into(),
            scan_interval: Duration::from_secs(60),
            segment_duration_ms: 4000,
            settle_age_secs: 0,
        };

        let scanner = DirectoryScanner::new(config, db.clone());
        let enqueued = scanner.scan_once()?;
        assert_eq!(enqueued, 1);

        let pending = db.get_pending_uploads(10)?;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].stream_id, "stream-abc");
        assert_eq!(pending[0].sequence_num, 1);

        // Second scan: already in outbox, should enqueue 0
        let enqueued2 = scanner.scan_once()?;
        assert_eq!(enqueued2, 0);

        Ok(())
    }
}
