//! News Signal Quality Probe (Architecture Revision 2).
//!
//! Analyzes video segments or streams for signal health issues common to 24/7 news operations:
//! - Black frames: `blackdetect=d=2.0:pic_th=0.98:pix_th=0.10`
//! - Frozen video: `freezedetect=noise=0.001:duration=2.0`
//! - Silent audio: `silencedetect=noise=-50dB:d=2.0`
//!
//! Parses FFmpeg filtergraph stderr output into structured signal events.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::process::Command;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignalEvent {
    pub start_sec: f64,
    pub end_sec: f64,
    pub duration_sec: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SignalProbeResult {
    pub has_anomalies: bool,
    pub black_events: Vec<SignalEvent>,
    pub freeze_events: Vec<SignalEvent>,
    pub silence_events: Vec<SignalEvent>,
}

/// Run FFmpeg signal health probe on a video file.
#[allow(dead_code)]
pub async fn probe_signal_health(
    ffmpeg_path: &str,
    input_path: &Path,
    duration_threshold_secs: f64,
) -> Result<SignalProbeResult> {
    let filter = format!(
        "[0:v]blackdetect=d={dur}:pic_th=0.98:pix_th=0.10,freezedetect=noise=0.001:duration={dur}[v];\
         [0:a]silencedetect=noise=-50dB:d={dur}[a]",
        dur = duration_threshold_secs
    );

    let output = Command::new(ffmpeg_path)
        .args([
            "-hide_banner",
            "-nostats",
            "-i",
            &input_path.to_string_lossy(),
            "-filter_complex",
            &filter,
            "-map",
            "[v]",
            "-map",
            "[a]",
            "-f",
            "null",
            "-",
        ])
        .output()
        .await
        .context("failed to execute ffmpeg signal probe")?;

    let stderr = String::from_utf8_lossy(&output.stderr);
    Ok(parse_probe_stderr(&stderr))
}

/// Parse stderr output from blackdetect, freezedetect, and silencedetect.
pub fn parse_probe_stderr(stderr: &str) -> SignalProbeResult {
    let mut black_events = Vec::new();
    let mut freeze_events = Vec::new();
    let mut silence_events = Vec::new();

    let mut current_black_start: Option<f64> = None;
    let mut current_freeze_start: Option<f64> = None;
    let mut current_silence_start: Option<f64> = None;

    for line in stderr.lines() {
        // ── Blackdetect ───────────────────────────────────────────────────────
        if let Some(pos) = line.find("black_start:") {
            if let Some(val) = extract_number(&line[pos + 12..]) {
                current_black_start = Some(val);
            }
        }
        if let Some(pos) = line.find("black_end:") {
            let rest = &line[pos + 10..];
            let end_sec = extract_number(rest);
            let dur_sec = if let Some(dpos) = rest.find("black_duration:") {
                extract_number(&rest[dpos + 15..])
            } else {
                None
            };

            if let (Some(end), Some(dur)) = (end_sec, dur_sec) {
                let start = current_black_start.take().unwrap_or(end - dur);
                black_events.push(SignalEvent {
                    start_sec: start,
                    end_sec: end,
                    duration_sec: dur,
                });
            }
        }

        // ── Freezedetect ──────────────────────────────────────────────────────
        if let Some(pos) = line.find("freeze_start:") {
            if let Some(val) = extract_number(&line[pos + 13..]) {
                current_freeze_start = Some(val);
            }
        }
        if let Some(pos) = line.find("freeze_end:") {
            let rest = &line[pos + 11..];
            let end_sec = extract_number(rest);
            let dur_sec = if let Some(dpos) = rest.find("freeze_duration:") {
                extract_number(&rest[dpos + 16..])
            } else {
                None
            };

            if let (Some(end), Some(dur)) = (end_sec, dur_sec) {
                let start = current_freeze_start.take().unwrap_or(end - dur);
                freeze_events.push(SignalEvent {
                    start_sec: start,
                    end_sec: end,
                    duration_sec: dur,
                });
            }
        }

        // ── Silencedetect ─────────────────────────────────────────────────────
        if let Some(pos) = line.find("silence_start:") {
            if let Some(val) = extract_number(&line[pos + 14..]) {
                current_silence_start = Some(val);
            }
        }
        if let Some(pos) = line.find("silence_end:") {
            let rest = &line[pos + 12..];
            let end_sec = extract_number(rest);
            let dur_sec = if let Some(dpos) = rest.find("silence_duration:") {
                extract_number(&rest[dpos + 17..])
            } else {
                None
            };

            if let (Some(end), Some(dur)) = (end_sec, dur_sec) {
                let start = current_silence_start.take().unwrap_or(end - dur);
                silence_events.push(SignalEvent {
                    start_sec: start,
                    end_sec: end,
                    duration_sec: dur,
                });
            }
        }
    }

    let has_anomalies = !black_events.is_empty() || !freeze_events.is_empty() || !silence_events.is_empty();

    SignalProbeResult {
        has_anomalies,
        black_events,
        freeze_events,
        silence_events,
    }
}

fn extract_number(s: &str) -> Option<f64> {
    let cleaned = s.trim_start();
    let end_idx = cleaned
        .find(|c: char| !c.is_numeric() && c != '.' && c != '-')
        .unwrap_or(cleaned.len());
    cleaned[..end_idx].parse::<f64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_black_and_freeze_and_silence() {
        let sample = r#"
[blackdetect @ 000001] black_start: 1.200 black_end: 4.500 black_duration: 3.300
[freezedetect @ 000002] freeze_start: 10.000
[freezedetect @ 000002] freeze_end: 15.200 freeze_duration: 5.200
[silencedetect @ 000003] silence_start: 20.100
[silencedetect @ 000003] silence_end: 24.100 | silence_duration: 4.000
"#;

        let res = parse_probe_stderr(sample);
        assert!(res.has_anomalies);
        assert_eq!(res.black_events.len(), 1);
        assert_eq!(res.black_events[0].duration_sec, 3.3);

        assert_eq!(res.freeze_events.len(), 1);
        assert_eq!(res.freeze_events[0].start_sec, 10.0);
        assert_eq!(res.freeze_events[0].duration_sec, 5.2);

        assert_eq!(res.silence_events.len(), 1);
        assert_eq!(res.silence_events[0].start_sec, 20.1);
        assert_eq!(res.silence_events[0].duration_sec, 4.0);
    }

    #[test]
    fn test_clean_stream_no_anomalies() {
        let clean = "[info] stream decode fine, frame=100 fps=30";
        let res = parse_probe_stderr(clean);
        assert!(!res.has_anomalies);
        assert!(res.black_events.is_empty());
        assert!(res.freeze_events.is_empty());
        assert!(res.silence_events.is_empty());
    }
}
