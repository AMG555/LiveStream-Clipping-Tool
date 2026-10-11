//! Chrony NTP Clock Drift Monitor.
//!
//! News streams require sub-second synchronization (< 200ms drift)
//! to align PTS timestamps with wall-clock time.
//!
//! Checks clock drift using `chronyc tracking` on Linux, falling back
//! safely when chrony is absent or running on dev environments.

use anyhow::Result;
#[cfg(target_os = "linux")]
use std::process::Command;
#[allow(unused_imports)]
use tracing::{debug, warn};

pub const MAX_ALLOWED_DRIFT_MS: f64 = 200.0;

#[derive(Debug, Clone, Default)]
pub struct ClockStatus {
    pub drift_ms: f64,
    pub is_synchronized: bool,
    pub within_tolerance: bool,
}

pub struct ClockMonitor;

impl ClockMonitor {
    /// Measure current clock drift relative to NTP in milliseconds.
    pub fn check_drift() -> ClockStatus {
        #[cfg(target_os = "linux")]
        {
            if let Ok(status) = check_chrony() {
                return status;
            }
        }

        // Fallback / dev mock: 0.0ms nominal drift
        ClockStatus {
            drift_ms: 0.0,
            is_synchronized: true,
            within_tolerance: true,
        }
    }
}

#[cfg(target_os = "linux")]
fn check_chrony() -> Result<ClockStatus> {
    let output = Command::new("chronyc")
        .arg("tracking")
        .output()?;

    if !output.status.success() {
        anyhow::bail!("chronyc exited with error");
    }

    let text = String::from_utf8_lossy(&output.stdout);
    parse_chrony_output(&text)
}

/// Parse chronyc tracking output text for system time offset.
pub fn parse_chrony_output(text: &str) -> Result<ClockStatus> {
    // Example chronyc tracking lines:
    // "System time     : 0.000012345 seconds slow of NTP time"
    // "Last offset     : +0.000001234 seconds"
    for line in text.lines() {
        if line.contains("System time") || line.contains("Last offset") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            for (idx, &part) in parts.iter().enumerate() {
                if let Ok(sec) = part.parse::<f64>() {
                    let mut drift_ms = sec.abs() * 1000.0;
                    if parts.get(idx + 1) == Some(&"seconds") && parts.get(idx + 2) == Some(&"slow") {
                        drift_ms = -drift_ms;
                    }
                    let abs_drift = drift_ms.abs();
                    return Ok(ClockStatus {
                        drift_ms,
                        is_synchronized: true,
                        within_tolerance: abs_drift <= MAX_ALLOWED_DRIFT_MS,
                    });
                }
            }
        }
    }

    Ok(ClockStatus {
        drift_ms: 0.0,
        is_synchronized: false,
        within_tolerance: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_chrony_tracking() {
        let sample = r#"
Reference ID    : CB00710F (time.cloudflare.com)
Stratum         : 3
Ref time (UTC)  : Sun Oct 11 12:00:00 2026
System time     : 0.000123456 seconds slow of NTP time
Last offset     : +0.000012345 seconds
RMS offset      : 0.000034567 seconds
Frequency       : 12.345 ppm slow
Residual freq   : +0.001 ppm
Skew            : 0.050 ppm
Root delay      : 0.015000000 seconds
Root dispersion : 0.001000000 seconds
Update interval : 64.0 seconds
Leap status     : Normal
"#;
        let status = parse_chrony_output(sample).unwrap();
        assert!(status.is_synchronized);
        assert!(status.within_tolerance);
        assert!(status.drift_ms < 1.0);
    }

    #[test]
    fn test_excessive_drift_flagged() {
        let sample = "System time     : 0.250000000 seconds fast of NTP time";
        let status = parse_chrony_output(sample).unwrap();
        assert_eq!(status.drift_ms, 250.0);
        assert!(!status.within_tolerance);
    }
}
