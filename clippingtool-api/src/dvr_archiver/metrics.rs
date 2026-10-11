//! DVR archiver Prometheus gauge exports.
//!
//! The `DvrArchiver` runs as a background task and cannot hold a reference to
//! the Prometheus registry directly. Instead it writes to two process-global
//! atomics that the `/metrics` scrape handler reads when building the text
//! exposition format.
//!
//! # Metrics
//!
//! `clippingtool_dvr_last_successful_upload_timestamp` — Unix timestamp (seconds)
//!     of the most recent segment successfully uploaded to R2. Zero = no upload
//!     since startup. This is the primary signal for the alert rules in
//!     `observability/alerts.yml`.
//!
//! `clippingtool_dvr_archived_segments_total` — monotonic counter of segments
//!     successfully archived to R2 since process startup.
//!
//! `clippingtool_dvr_circuit_breaker_open` — 1 when the R2 circuit breaker is
//!     open (uploads suspended), 0 when closed/half-open. Allows a Grafana panel
//!     to show "R2 uploads suspended" at a glance.
//!
//! # Usage
//!
//! The `DvrArchiver` writes to these globals on each successful/failed upload.
//! The `/metrics` handler calls `render_dvr_metrics()` to append the gauge lines.

use std::sync::atomic::{AtomicU64, Ordering};

// ── Global atomics written by DvrArchiver, read by /metrics ──────────────────

/// Unix timestamp (secs) of the most recent successful R2 upload.
/// Zero = no upload since startup.
pub static DVR_LAST_UPLOAD_TS: AtomicU64 = AtomicU64::new(0);

/// Total segments successfully archived since process start.
pub static DVR_ARCHIVED_TOTAL: AtomicU64 = AtomicU64::new(0);

/// 1 when the circuit breaker is open, 0 otherwise.
pub static DVR_CB_OPEN: AtomicU64 = AtomicU64::new(0);

// ── Prometheus text exposition ────────────────────────────────────────────────

/// Render DVR archiver metrics in Prometheus text format.
///
/// Appended to the output of `metrics_handle.render()` in the `/metrics` handler.
pub fn render_dvr_metrics() -> String {
    let last_ts   = DVR_LAST_UPLOAD_TS.load(Ordering::Relaxed);
    let total     = DVR_ARCHIVED_TOTAL.load(Ordering::Relaxed);
    let cb_open   = DVR_CB_OPEN.load(Ordering::Relaxed);

    format!(
        "# HELP clippingtool_dvr_last_successful_upload_timestamp Unix timestamp of the most recent successful DVR segment upload to R2. 0 = none since startup.\n\
         # TYPE clippingtool_dvr_last_successful_upload_timestamp gauge\n\
         clippingtool_dvr_last_successful_upload_timestamp {last_ts}\n\
         # HELP clippingtool_dvr_archived_segments_total Total DVR segments successfully archived to R2 since startup.\n\
         # TYPE clippingtool_dvr_archived_segments_total counter\n\
         clippingtool_dvr_archived_segments_total {total}\n\
         # HELP clippingtool_dvr_circuit_breaker_open 1 when the R2 upload circuit breaker is open (uploads suspended), 0 otherwise.\n\
         # TYPE clippingtool_dvr_circuit_breaker_open gauge\n\
         clippingtool_dvr_circuit_breaker_open {cb_open}\n",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_contains_all_metric_names() {
        let output = render_dvr_metrics();
        assert!(output.contains("clippingtool_dvr_last_successful_upload_timestamp"),
            "must contain last_upload metric");
        assert!(output.contains("clippingtool_dvr_archived_segments_total"),
            "must contain archived_total metric");
        assert!(output.contains("clippingtool_dvr_circuit_breaker_open"),
            "must contain circuit_breaker metric");
    }

    #[test]
    fn render_reflects_written_values() {
        DVR_LAST_UPLOAD_TS.store(1_700_000_000, Ordering::Relaxed);
        DVR_ARCHIVED_TOTAL.store(42, Ordering::Relaxed);
        DVR_CB_OPEN.store(1, Ordering::Relaxed);

        let output = render_dvr_metrics();
        assert!(output.contains("clippingtool_dvr_last_successful_upload_timestamp 1700000000"),
            "must render stored timestamp");
        assert!(output.contains("clippingtool_dvr_archived_segments_total 42"),
            "must render stored total");
        assert!(output.contains("clippingtool_dvr_circuit_breaker_open 1"),
            "must render CB open=1");

        // Reset for other tests
        DVR_LAST_UPLOAD_TS.store(0, Ordering::Relaxed);
        DVR_ARCHIVED_TOTAL.store(0, Ordering::Relaxed);
        DVR_CB_OPEN.store(0, Ordering::Relaxed);
    }
}
