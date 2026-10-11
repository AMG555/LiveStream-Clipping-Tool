#![allow(dead_code)]

use anyhow::{Context, Result};
use serde::Deserialize;
use tokio::process::Command;

/// Key metadata extracted from a video file.
#[derive(Debug, Clone)]
pub struct VideoInfo {
    pub duration_secs: f64,
    pub width:         u32,
    pub height:        u32,
    pub video_codec:   String,
    pub audio_codec:   Option<String>,
    pub bitrate_kbps:  u32,
    pub fps:           f32,
}

#[derive(Debug, Deserialize)]
struct ProbeOutput {
    streams: Vec<ProbeStream>,
    format:  ProbeFormat,
}

#[derive(Debug, Deserialize)]
struct ProbeStream {
    codec_type:  Option<String>,
    codec_name:  Option<String>,
    width:       Option<u32>,
    height:      Option<u32>,
    r_frame_rate: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
    bit_rate: Option<String>,
}

/// Run ffprobe and return video metadata.
pub async fn probe_video(ffprobe_path: &str, input: &str) -> Result<VideoInfo> {
    let output = Command::new(ffprobe_path)
        .args([
            "-v",           "quiet",
            "-print_format","json",
            "-show_streams",
            "-show_format",
            input,
        ])
        .output()
        .await
        .context("failed to spawn ffprobe")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!("ffprobe failed: {}", stderr);
    }

    let probe: ProbeOutput = serde_json::from_slice(&output.stdout)
        .context("failed to parse ffprobe output")?;

    let video_stream = probe.streams.iter()
        .find(|s| s.codec_type.as_deref() == Some("video"))
        .ok_or_else(|| anyhow::anyhow!("no video stream found in '{}'", input))?;

    let audio_codec = probe.streams.iter()
        .find(|s| s.codec_type.as_deref() == Some("audio"))
        .and_then(|s| s.codec_name.clone());

    let duration_secs = probe.format.duration
        .as_deref()
        .and_then(|d| d.parse::<f64>().ok())
        .unwrap_or(0.0);

    let bitrate_kbps = probe.format.bit_rate
        .as_deref()
        .and_then(|b| b.parse::<u64>().ok())
        .map(|b| (b / 1000) as u32)
        .unwrap_or(0);

    // Parse frame rate: "30000/1001" or "30/1"
    let fps = video_stream.r_frame_rate.as_deref()
        .and_then(|fr| {
            let parts: Vec<&str> = fr.split('/').collect();
            if parts.len() == 2 {
                let num: f32 = parts[0].parse().ok()?;
                let den: f32 = parts[1].parse().ok()?;
                if den > 0.0 { Some(num / den) } else { None }
            } else {
                fr.parse().ok()
            }
        })
        .unwrap_or(30.0);

    Ok(VideoInfo {
        duration_secs,
        width:       video_stream.width.unwrap_or(0),
        height:      video_stream.height.unwrap_or(0),
        video_codec: video_stream.codec_name.clone().unwrap_or_default(),
        audio_codec,
        bitrate_kbps,
        fps,
    })
}
