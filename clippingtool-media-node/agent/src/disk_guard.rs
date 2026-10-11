//! 5-Tier Disk Pressure Policy and Local NVMe Retention Manager.
//!
//! Tiers based on NVMe disk usage percentage:
//! 1. Nominal   (< 70%): Prune verified segments older than local_window_hours (default 12h).
//! 2. Warning   (70% - 80%): Prune verified segments older than 6h.
//! 3. Alert     (80% - 90%): Prune verified segments older than 2h.
//! 4. Emergency (90% - 95%): Prune ALL verified segments immediately (0h).
//! 5. Panic     (> 95%): Shed streams, halt new recordings.
//!
//! CRITICAL INVARIANT: NEVER delete un-verified or un-uploaded segments from disk!

use anyhow::Result;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{error, info, warn};

use crate::outbox::OutboxDb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskTier {
    Nominal,
    Warning,
    Alert,
    Emergency,
    Panic,
}

impl DiskTier {
    pub fn from_used_percent(pct: f64) -> Self {
        if pct < 70.0 {
            DiskTier::Nominal
        } else if pct < 80.0 {
            DiskTier::Warning
        } else if pct < 90.0 {
            DiskTier::Alert
        } else if pct < 95.0 {
            DiskTier::Emergency
        } else {
            DiskTier::Panic
        }
    }

    /// Max age in milliseconds for keeping verified segments on disk
    pub fn retention_window_ms(&self, default_window_hours: u32) -> i64 {
        match self {
            DiskTier::Nominal => (default_window_hours as i64) * 3600 * 1000,
            DiskTier::Warning => 6 * 3600 * 1000,
            DiskTier::Alert => 2 * 3600 * 1000,
            DiskTier::Emergency => 0, // Prune all verified immediately
            DiskTier::Panic => 0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DiskGuardConfig {
    pub recording_path: PathBuf,
    pub local_window_hours: u32, // Default 12 hours
    pub check_interval: Duration,
}

impl Default for DiskGuardConfig {
    fn default() -> Self {
        Self {
            recording_path: PathBuf::from(
                std::env::var("RECORDING_PATH").unwrap_or_else(|_| "/mnt/nvme/recordings".into()),
            ),
            local_window_hours: std::env::var("LOCAL_DVR_WINDOW_HOURS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(12),
            check_interval: Duration::from_secs(60),
        }
    }
}

pub struct DiskGuard {
    config: DiskGuardConfig,
    outbox: OutboxDb,
}

impl DiskGuard {
    pub fn new(config: DiskGuardConfig, outbox: OutboxDb) -> Self {
        Self { config, outbox }
    }

    /// Get current disk usage percentage for the recordings path.
    pub fn get_disk_usage_pct(&self) -> f64 {
        #[cfg(target_os = "linux")]
        {
            if let Ok(c_path) = std::ffi::CString::new(self.config.recording_path.to_string_lossy().as_bytes()) {
                let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
                let ret = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
                if ret == 0 && stat.f_blocks > 0 {
                    let total = stat.f_blocks as f64;
                    let free = stat.f_bfree as f64;
                    let used = total - free;
                    return (used / total) * 100.0;
                }
            }
        }

        // Mock / fallback for dev or non-linux: 50.0% nominal
        50.0
    }

    /// Run a single prune pass based on current disk usage and policy.
    pub fn enforce_policy(&self, usage_pct_override: Option<f64>) -> Result<(DiskTier, usize)> {
        let usage_pct = usage_pct_override.unwrap_or_else(|| self.get_disk_usage_pct());
        let tier = DiskTier::from_used_percent(usage_pct);

        if tier == DiskTier::Panic {
            error!(
                pct = usage_pct,
                "DISK CRITICAL PANIC (>95%): Disk full, shedding streams. Refusing to delete unverified segments."
            );
        } else if tier == DiskTier::Emergency {
            warn!(
                pct = usage_pct,
                "DISK EMERGENCY (90-95%): Pruning all verified segments immediately."
            );
        } else if tier == DiskTier::Alert {
            warn!(
                pct = usage_pct,
                "DISK ALERT (80-90%): Accelerating pruning to 2h window."
            );
        }

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64;

        let window_ms = tier.retention_window_ms(self.config.local_window_hours);
        let cutoff_epoch_ms = now_ms.saturating_sub(window_ms);

        // Fetch up to 100 verified segments eligible for pruning
        let eligible = self.outbox.get_verified_for_cleanup(cutoff_epoch_ms, 100)?;
        let mut pruned = 0;

        for entry in eligible {
            let path = Path::new(&entry.file_path);
            if path.exists() {
                if let Err(e) = std::fs::remove_file(path) {
                    warn!(file = %entry.file_path, err = %e, "failed unlinking verified segment");
                    continue;
                }
            }
            self.outbox.mark_local_deleted(entry.id)?;
            pruned += 1;
        }

        if pruned > 0 {
            info!(
                tier = ?tier,
                pruned = pruned,
                cutoff_ms = cutoff_epoch_ms,
                "pruned verified local segments from disk"
            );
        }

        Ok((tier, pruned))
    }

    /// Background loop for disk guarding
    pub async fn run_loop(self) {
        let mut interval = tokio::time::interval(self.config.check_interval);
        loop {
            interval.tick().await;
            if let Err(e) = self.enforce_policy(None) {
                error!("disk guard error: {}", e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outbox::NewOutboxEntry;

    #[test]
    fn test_disk_tier_thresholds() {
        assert_eq!(DiskTier::from_used_percent(50.0), DiskTier::Nominal);
        assert_eq!(DiskTier::from_used_percent(75.0), DiskTier::Warning);
        assert_eq!(DiskTier::from_used_percent(85.0), DiskTier::Alert);
        assert_eq!(DiskTier::from_used_percent(92.0), DiskTier::Emergency);
        assert_eq!(DiskTier::from_used_percent(96.0), DiskTier::Panic);
    }

    #[test]
    fn test_prune_only_verified() -> Result<()> {
        let temp_dir = tempfile::tempdir()?;
        let seg_unverified = temp_dir.path().join("unverified.ts");
        let seg_verified_old = temp_dir.path().join("verified_old.ts");
        let seg_verified_recent = temp_dir.path().join("verified_recent.ts");

        std::fs::write(&seg_unverified, b"1")?;
        std::fs::write(&seg_verified_old, b"2")?;
        std::fs::write(&seg_verified_recent, b"3")?;

        let db = OutboxDb::in_memory()?;

        // 1. Unverified segment
        let _id1 = db.enqueue_segment(&NewOutboxEntry {
            stream_id: "s1".into(),
            file_path: seg_unverified.to_string_lossy().to_string(),
            object_key: "k1".into(),
            file_size_bytes: 1,
            start_epoch_ms: 1000,
            duration_ms: 4000,
            sequence_num: 1,
        })?.unwrap();

        // 2. Verified old segment (age > 12h = 43_200_000ms)
        let id2 = db.enqueue_segment(&NewOutboxEntry {
            stream_id: "s1".into(),
            file_path: seg_verified_old.to_string_lossy().to_string(),
            object_key: "k2".into(),
            file_size_bytes: 1,
            start_epoch_ms: 1000,
            duration_ms: 4000,
            sequence_num: 2,
        })?.unwrap();
        db.mark_uploading(id2)?;
        db.mark_uploaded(id2, "etag")?;
        db.mark_verified(id2)?;

        // 3. Verified recent segment (age = current time)
        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
        let id3 = db.enqueue_segment(&NewOutboxEntry {
            stream_id: "s1".into(),
            file_path: seg_verified_recent.to_string_lossy().to_string(),
            object_key: "k3".into(),
            file_size_bytes: 1,
            start_epoch_ms: now_ms,
            duration_ms: 4000,
            sequence_num: 3,
        })?.unwrap();
        db.mark_uploading(id3)?;
        db.mark_uploaded(id3, "etag")?;
        db.mark_verified(id3)?;

        let guard = DiskGuard::new(
            DiskGuardConfig {
                recording_path: temp_dir.path().to_path_buf(),
                local_window_hours: 12,
                check_interval: Duration::from_secs(60),
            },
            db.clone(),
        );

        // Run policy under Nominal load (50% used)
        let (tier, pruned) = guard.enforce_policy(Some(50.0))?;
        assert_eq!(tier, DiskTier::Nominal);
        assert_eq!(pruned, 1);

        // Verified old file should be deleted
        assert!(!seg_verified_old.exists());
        // Unverified file MUST still exist!
        assert!(seg_unverified.exists());
        // Verified recent file within 12h window MUST still exist!
        assert!(seg_verified_recent.exists());

        Ok(())
    }
}
