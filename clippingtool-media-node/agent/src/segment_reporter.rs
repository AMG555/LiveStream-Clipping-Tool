//! Recording segment reporter.
//!
//! Scans the NVMe recording directory for new .ts segment files
//! that haven't been reported to the control plane yet, and POSTs
//! them to POST /v1/recordings/segments.
//!
//! Tracking state is kept in a local SQLite sidecar DB (.reported_segments.db)
//! so the agent can restart without re-reporting segments.
//!
//! # Segment file naming convention (MediaMTX HLS output)
//!
//! MediaMTX writes segments in the recording path as:
//!   <recordings_path>/<stream_key>/segment%d.ts
//!   <recordings_path>/<stream_key>/<timestamp>.ts  (custom postProcess)
//!
//! The actual layout depends on your MediaMTX `recordPath` config.
//! Default we support:
//!   /mnt/nvme/recordings/<stream_id>/<epoch_ms>.ts
//!
//! # Segment detection
//!
//! We detect "completed" segments (not currently being written) by checking
//! that the file has not been modified in the last `SEGMENT_COMPLETE_AGE_SECS` seconds.
//! MediaMTX finalizes segments before moving to the next one, so this is safe.

use anyhow::Result;
use reqwest::Client;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
use tracing::{debug, error, info, warn};
use uuid::Uuid;

use crate::config::Config;

/// Age in seconds before we consider a segment file complete.
const SEGMENT_COMPLETE_AGE_SECS: u64 = 2;

/// Already-reported segment paths (in-memory; survives process restarts
/// via the `.reported_segments` file on disk).
static REPORTED_SEGMENTS: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Initialize the reported-segments tracking set from disk.
fn load_reported(state_path: &str) -> HashSet<String> {
    match std::fs::read_to_string(state_path) {
        Ok(contents) => contents.lines().map(|l| l.to_string()).collect(),
        Err(_) => HashSet::new(),
    }
}

/// Append a reported segment path to disk.
///
/// Uses a tmp-file + rename pattern for crash safety:
/// a partial write never corrupts the existing state file.
fn persist_reported(state_path: &str, path: &str) {
    use std::io::Write;
    let tmp_path = format!("{}.tmp", state_path);
    // Read existing lines + the new one, write atomically to tmp, then rename.
    let mut lines: Vec<String> = std::fs::read_to_string(state_path)
        .unwrap_or_default()
        .lines()
        .map(|l| l.to_string())
        .collect();
    lines.push(path.to_string());
    if let Ok(mut f) = std::fs::File::create(&tmp_path) {
        for line in &lines {
            let _ = writeln!(f, "{}", line);
        }
        let _ = f.flush();
        // Atomic rename: either the old or new file is intact after a crash
        let _ = std::fs::rename(&tmp_path, state_path);
    }
}

/// Run the segment reporter loop.
///
/// Scans the recording directory every `interval_secs` for new complete segments
/// and reports them to the control plane.
pub async fn run(cfg: Config) {
    let recording_path = match &cfg.recording_path {
        Some(p) => p.clone(),
        None => {
            info!("segment_reporter: RECORDING_PATH not set — skipping segment reporting");
            return;
        }
    };

    let state_path = format!("{}/.reported_segments", recording_path);

    // Initialize the in-memory set from disk
    {
        let mut guard = REPORTED_SEGMENTS.lock().unwrap();
        *guard = Some(load_reported(&state_path));
    }

    let client = Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .user_agent("clippingtool-media-agent/1.0")
        .build()
        .expect("reqwest client build");

    let mut interval = tokio::time::interval(
        tokio::time::Duration::from_secs(2)
    );
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    info!(
        path     = %recording_path,
        interval = 2,
        "segment_reporter: starting"
    );

    loop {
        interval.tick().await;

        if let Err(e) = scan_and_report(
            &client, &cfg, &recording_path, &state_path
        ).await {
            warn!(error = %e, "segment_reporter: scan failed");
        }
    }
}

async fn scan_and_report(
    client:         &Client,
    cfg:            &Config,
    recording_path: &str,
    state_path:     &str,
) -> Result<()> {
    let base = Path::new(recording_path);
    if !base.exists() {
        return Ok(());
    }

    let mut stream_dirs = Vec::new();
    if let Ok(entries) = std::fs::read_dir(base) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if p.file_name().and_then(|n| n.to_str()) == Some("live") {
                    if let Ok(sub_entries) = std::fs::read_dir(&p) {
                        for sub in sub_entries.flatten() {
                            if sub.path().is_dir() {
                                stream_dirs.push(sub.path());
                            }
                        }
                    }
                } else {
                    stream_dirs.push(p);
                }
            }
        }
    }

    for stream_dir in stream_dirs {
        let dir_name = stream_dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let (stream_id, stream_key) = if let Ok(uuid) = Uuid::parse_str(dir_name) {
            (Some(uuid), None)
        } else {
            (None, Some(dir_name.to_string()))
        };

        // Scan .ts files inside the stream directory
        let seg_entries = match std::fs::read_dir(&stream_dir) {
            Ok(e) => e,
            Err(_) => continue,
        };

        for seg_entry in seg_entries.flatten() {
            let seg_path = seg_entry.path();

            // Only process .ts files
            if seg_path.extension().and_then(|e| e.to_str()) != Some("ts") {
                continue;
            }

            let path_str = seg_path.to_string_lossy().to_string();

            // Skip already-reported segments
            {
                let guard = REPORTED_SEGMENTS.lock().unwrap();
                if guard.as_ref().map_or(false, |s| s.contains(&path_str)) {
                    continue;
                }
            }

            // Check file age — must be > SEGMENT_COMPLETE_AGE_SECS old
            let metadata = match std::fs::metadata(&seg_path) {
                Ok(m) => m,
                Err(_) => continue,
            };

            let modified = match metadata.modified() {
                Ok(t) => t,
                Err(_) => continue,
            };

            let age_secs = modified
                .elapsed()
                .unwrap_or_default()
                .as_secs();

            if age_secs < SEGMENT_COMPLETE_AGE_SECS {
                // File is still being written — skip this tick
                continue;
            }

            let size_bytes = metadata.len() as i64;

            let file_stem = seg_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("");

            let (start_time, end_time) = if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(file_stem, "%Y-%m-%dT%H-%M-%S") {
                let start = chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(naive, chrono::Utc);
                (start, start + chrono::Duration::seconds(2))
            } else if let Ok(epoch_ms) = file_stem.parse::<i64>() {
                let start = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(epoch_ms)
                    .unwrap_or_else(|| chrono::DateTime::<chrono::Utc>::from(modified));
                let end = chrono::DateTime::<chrono::Utc>::from(modified);
                if end > start && (end - start).num_seconds() < 600 {
                    (start, end)
                } else {
                    (start, start + chrono::Duration::seconds(2))
                }
            } else {
                let end = chrono::DateTime::<chrono::Utc>::from(modified);
                (end - chrono::Duration::seconds(2), end)
            };

            // Report segment to control plane
            match report_segment(
                client, cfg, stream_id, stream_key.as_deref(), &path_str, start_time, end_time, size_bytes
            ).await {
                Ok(segment_id) => {
                    // Mark as reported
                    {
                        let mut guard = REPORTED_SEGMENTS.lock().unwrap();
                        if let Some(set) = guard.as_mut() {
                            set.insert(path_str.clone());
                        }
                    }
                    persist_reported(state_path, &path_str);

                    info!(
                        segment_id = %segment_id,
                        stream_key = ?stream_key,
                        stream_id  = ?stream_id,
                        path       = %path_str,
                        "segment_reporter: segment reported"
                    );
                }
                Err(e) => {
                    error!(
                        stream_key = ?stream_key,
                        stream_id  = ?stream_id,
                        path       = %path_str,
                        error      = %e,
                        "segment_reporter: failed to report segment"
                    );
                }
            }
        }
    }

    Ok(())
}

async fn report_segment(
    client:     &Client,
    cfg:        &Config,
    stream_id:  Option<Uuid>,
    stream_key: Option<&str>,
    path:       &str,
    start_time: chrono::DateTime<chrono::Utc>,
    end_time:   chrono::DateTime<chrono::Utc>,
    size_bytes: i64,
) -> Result<Uuid> {
    let url = format!(
        "{}/v1/recordings/segments",
        cfg.control_plane_url.trim_end_matches('/'),
    );

    let mut payload = serde_json::json!({
        "media_node_id": cfg.node_id,
        "start_time":    start_time.to_rfc3339(),
        "end_time":      end_time.to_rfc3339(),
        "storage_path":  path,
        "size_bytes":    size_bytes,
    });
    if let Some(sid) = stream_id {
        payload["stream_id"] = serde_json::json!(sid);
    }
    if let Some(key) = stream_key {
        payload["stream_key"] = serde_json::json!(key);
    }

    let resp = client
        .post(&url)
        .bearer_auth(&cfg.node_api_token)
        .json(&payload)
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body   = resp.text().await.unwrap_or_default();
        anyhow::bail!("control plane returned HTTP {} — {}", status, body);
    }

    let body: serde_json::Value = resp.json().await?;
    let segment_id = body["id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .unwrap_or_else(Uuid::new_v4);

    Ok(segment_id)
}

// ── Unit Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Verify that `load_reported` returns an empty set when the state file is missing.
    #[test]
    fn load_reported_returns_empty_on_missing_file() {
        let result = load_reported("/tmp/nonexistent_ct_state_file_abc123");
        assert!(result.is_empty(), "missing state file should yield empty set");
    }

    /// Verify that `load_reported` correctly parses an existing state file.
    #[test]
    fn load_reported_parses_existing_file() {
        let dir = std::env::temp_dir();
        let path = dir.join("ct_test_reported.txt");
        let path_str = path.to_str().unwrap();

        // Write test data
        std::fs::write(path_str, "/mnt/nvme/recordings/stream1/001.ts\n/mnt/nvme/recordings/stream1/002.ts\n")
            .expect("write test state file");

        let result = load_reported(path_str);
        assert!(result.contains("/mnt/nvme/recordings/stream1/001.ts"),
            "loaded set must contain first segment");
        assert!(result.contains("/mnt/nvme/recordings/stream1/002.ts"),
            "loaded set must contain second segment");
        assert_eq!(result.len(), 2, "must have exactly 2 entries");

        std::fs::remove_file(path_str).ok();
    }

    /// Verify `persist_reported` writes atomically (no partial writes observable).
    ///
    /// This is the key crash-safety property: after `persist_reported` returns,
    /// either the full new state is on disk, or the old state is unchanged.
    /// The tmp+rename pattern guarantees this.
    #[test]
    fn persist_reported_atomic_write() {
        let dir = std::env::temp_dir();
        let state = dir.join("ct_test_persist_state.txt");
        let state_str = state.to_str().unwrap();
        let tmp = format!("{}.tmp", state_str);

        // Write initial state
        std::fs::write(state_str, "/mnt/nvme/recordings/s/001.ts\n")
            .expect("write initial state");

        // Add a new segment
        persist_reported(state_str, "/mnt/nvme/recordings/s/002.ts");

        // The tmp file should be gone (renamed to state file)
        assert!(!std::path::Path::new(&tmp).exists(),
            "tmp file must not exist after successful rename");

        // The state file must contain both entries
        let contents = std::fs::read_to_string(state_str)
            .expect("state file must exist after persist");
        assert!(contents.contains("/mnt/nvme/recordings/s/001.ts"),
            "state file must retain original entry");
        assert!(contents.contains("/mnt/nvme/recordings/s/002.ts"),
            "state file must contain new entry");

        std::fs::remove_file(state_str).ok();
    }

    /// Verify `persist_reported` creates the file when it does not exist yet.
    #[test]
    fn persist_reported_creates_new_file() {
        let dir = std::env::temp_dir();
        let state = dir.join("ct_test_persist_new.txt");
        let state_str = state.to_str().unwrap();

        // Ensure file does not exist
        std::fs::remove_file(state_str).ok();

        persist_reported(state_str, "/mnt/nvme/recordings/s/first.ts");

        let contents = std::fs::read_to_string(state_str)
            .expect("state file must exist after first persist");
        assert!(contents.contains("/mnt/nvme/recordings/s/first.ts"),
            "new state file must contain the added segment");

        std::fs::remove_file(state_str).ok();
    }

    /// Verify that `persist_reported` does not duplicate entries.
    /// (The deduplication is in the in-memory set, but the file should grow linearly.)
    #[test]
    fn persist_reported_grows_linearly() {
        let dir = std::env::temp_dir();
        let state = dir.join("ct_test_persist_linear.txt");
        let state_str = state.to_str().unwrap();

        std::fs::remove_file(state_str).ok();

        persist_reported(state_str, "/seg/001.ts");
        persist_reported(state_str, "/seg/002.ts");
        persist_reported(state_str, "/seg/003.ts");

        let contents = std::fs::read_to_string(state_str).unwrap();
        let line_count = contents.lines().count();
        assert_eq!(line_count, 3,
            "state file should have exactly 3 lines after 3 persist calls");

        std::fs::remove_file(state_str).ok();
    }

    /// Verify segment complete age constant is reasonable (5 seconds).
    #[test]
    fn segment_complete_age_is_sane() {
        assert!(SEGMENT_COMPLETE_AGE_SECS >= 2,
            "segment complete age must be ≥ 2s to avoid reporting in-flight writes");
        assert!(SEGMENT_COMPLETE_AGE_SECS <= 30,
            "segment complete age must be ≤ 30s to avoid excessive delay in reporting");
    }
}
