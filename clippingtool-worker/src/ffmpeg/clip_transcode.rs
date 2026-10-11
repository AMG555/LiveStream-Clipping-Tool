//! Clip transcode job handler: full decode → filter graph → encode pipeline.
//!
//! Used when the user requests:
//! - Crop / resize / aspect ratio change
//! - Logo/watermark overlay
//! - Text overlay (title card, lower thirds)
//! - Format conversion (e.g. to 9:16 for Reels/Shorts)
//!
//! # Filter graph construction
//! Filters are composed in this order:
//! 1. Scale/crop (geometric transforms)
//! 2. Logo overlay (if requested)
//! 3. Text overlay (drawtext filter)
//!
//! # Encoder choice
//! - libx264 for H264Baseline and H264High (default)
//! - libx265 for H265
//! - libvpx-vp9 for VP9 (outputs .webm with libopus audio)
//!
//! # Audio codec selection
//! H264/H265 outputs use AAC in MP4. VP9 outputs use libopus in WebM.
//! When the source audio is already AAC 48kHz stereo and the target is H264/H265,
//! `-c:a copy` is used to avoid a re-encode generation loss.

use anyhow::{Context, Result};
use std::path::PathBuf;
use tokio::process::Command;
use tracing::{info, instrument};
use uuid::Uuid;

use crate::{
    config::Config,
    ffmpeg::{callback, clip_copy::generate_thumbnail_from_file},
    jobs::types::{ClipTranscodePayload, TextOverlay, VideoPreset},
    storage::r2::R2Client,
};

/// Execute a clip transcode job.
#[instrument(skip(payload, r2, cfg), fields(
    clip_id  = %payload.clip_id,
    job_id   = %job_id,
    preset   = ?payload.video_preset,
    has_crop = payload.crop_filter.is_some(),
    has_logo = payload.logo_key.is_some(),
    has_text = payload.text_overlay.is_some(),
))]
pub async fn run_clip_transcode(
    payload: ClipTranscodePayload,
    job_id:  Uuid,
    r2:      &R2Client,
    cfg:     &Config,
) -> Result<()> {
    let work_dir = PathBuf::from(&cfg.work_dir);
    let job_dir  = work_dir.join(payload.clip_id.to_string());
    tokio::fs::create_dir_all(&job_dir).await?;

    // VP9 requires WebM container; all other presets use MP4.
    let is_vp9 = matches!(payload.video_preset, VideoPreset::Vp9);
    let output_ext  = if is_vp9 { "output.webm" } else { "output.mp4" };
    let output_file = job_dir.join(output_ext);
    let thumb_file  = job_dir.join("thumbnail.jpg");

    // ── 1. Download logo from R2 if needed ───────────────────────────────────
    let logo_path = if let Some(ref logo_key) = payload.logo_key {
        if logo_key.starts_with("text:") {
            None
        } else {
            let lp = job_dir.join("logo.png");
            match r2.download_file(logo_key, &lp).await {
                Ok(_) => Some(lp),
                Err(e) => {
                    tracing::warn!("transcode: failed to download logo from R2: {}", e);
                    None
                }
            }
        }
    } else {
        None
    };

    // ── 2. Build filter graph ─────────────────────────────────────────────────
    let filter_chain = build_filter_graph(&payload, &logo_path);

    // ── 3. Select encoder ─────────────────────────────────────────────────────
    let (vcodec, preset_args) = encoder_args(&payload.video_preset);

    // ── 4. Resolve source path ───────────────────────────────────────────────
    // If local mock R2 is used, resolve local file path directly to avoid broken HTTP/tunnel URLs
    let resolved_source = if let Some(idx) = payload.source_path.find("/mock-storage/") {
        let key = &payload.source_path[idx + "/mock-storage/".len()..];
        let local_mock = PathBuf::from("/tmp/clippingtool/r2").join(key);
        if local_mock.exists() {
            local_mock.to_str().unwrap().to_string()
        } else {
            payload.source_path.clone()
        }
    } else {
        payload.source_path.clone()
    };

    // ── 5. Build and run FFmpeg command ───────────────────────────────────────
    let mut cmd = Command::new(&cfg.ffmpeg_path);
    cmd.args(["-i", &resolved_source]);

    // Add logo as second input if needed
    if let Some(ref lp) = logo_path {
        cmd.args(["-i", lp.to_str().unwrap()]);
    }

    // Filter graph
    if !filter_chain.is_empty() {
        cmd.args(["-filter_complex", &filter_chain]);
        // Map the final filtered video stream from the filter graph output label.
        cmd.args(["-map", "[vout]"]);
    } else {
        // No filter graph — explicitly map the first video stream.
        // Without this, FFmpeg may silently drop video when the input contains
        // multiple video streams (e.g. embedded cover art in MP4 containers).
        cmd.args(["-map", "0:v?"]);
    }

    // Map audio (optional — some clips may have no audio track)
    cmd.args(["-map", "0:a?"]);

    // Video encoder
    cmd.args(["-c:v", vcodec]);
    cmd.args(preset_args);
    cmd.args(["-crf", &payload.crf.to_string()]);

    // Audio encoder:
    // - VP9 → libopus (required for WebM container)
    // - H264/H265 with AAC 48kHz source → stream copy (no generation loss)
    // - H264/H265 with other source audio → transcode to AAC 48kHz
    if is_vp9 {
        cmd.args([
            "-c:a",  "libopus",
            "-b:a",  &format!("{}k", payload.audio_bitrate_kbps),
            "-ar",   "48000",
        ]);
    } else if payload.source_audio_codec.as_deref() == Some("aac")
        && payload.source_audio_sample_rate == Some(48000)
    {
        // Source is already AAC 48kHz — copy to avoid re-encode loss
        cmd.args(["-c:a", "copy"]);
    } else {
        cmd.args([
            "-c:a",  "aac",
            "-b:a",  &format!("{}k", payload.audio_bitrate_kbps),
            "-ar",   "48000",
        ]);
    }

    // Output container flags
    if is_vp9 {
        // WebM does not use movflags
        cmd.args(["-y", output_file.to_str().unwrap()]);
    } else {
        cmd.args([
            "-movflags", "+faststart",
            "-y",
            output_file.to_str().unwrap(),
        ]);
    }

    info!(
        clip_id = %payload.clip_id,
        filter  = %filter_chain,
        "transcode: starting ffmpeg"
    );

    let status = cmd.status()
        .await
        .context("failed to spawn ffmpeg for transcode")?;

    if !status.success() {
        anyhow::bail!(
            "ffmpeg transcode failed with exit code: {}",
            status.code().unwrap_or(-1)
        );
    }

    info!(output = %output_file.display(), "transcode: ffmpeg completed");

    // ── 5. Upload to R2 ───────────────────────────────────────────────────────
    let storage_bytes: i64 = tokio::fs::metadata(&output_file)
        .await
        .map(|m| m.len() as i64)
        .unwrap_or(0);

    let content_type = if is_vp9 { "video/webm" } else { "video/mp4" };
    r2.upload_file(&payload.output_key, &output_file, content_type)
        .await
        .context("transcode: R2 upload failed")?;

    info!(r2_key = %payload.output_key, storage_bytes = storage_bytes, "transcode: uploaded to R2");

    // ── 6. Optional thumbnail ─────────────────────────────────────────────────
    if payload.generate_thumbnail {
        generate_thumbnail_from_file(
            &cfg.ffmpeg_path,
            output_file.to_str().unwrap(),
            thumb_file.to_str().unwrap(),
            1.0,
            1280,
            85,
        )
        .await?;

        let thumb_key = payload.output_key
            .replace(".webm", "_thumb.jpg")
            .replace(".mp4", "_thumb.jpg")
            .replace("clips/", "thumbnails/");

        r2.upload_file(&thumb_key, &thumb_file, "image/jpeg")
            .await
            .context("transcode: thumbnail R2 upload failed")?;

        let thumb_key_clips = payload.output_key
            .replace(".webm", "_thumb.jpg")
            .replace(".mp4", "_thumb.jpg");
        let _ = r2.upload_file(&thumb_key_clips, &thumb_file, "image/jpeg").await;

        info!(r2_key = %thumb_key, "transcode: thumbnail uploaded");
    }

    // ── 7. Cleanup ────────────────────────────────────────────────────────────
    tokio::fs::remove_dir_all(&job_dir).await.ok();

    // ── 8. Report success to control plane ───────────────────────────────────
    callback::report_complete(payload.clip_id, job_id, &payload.output_key, storage_bytes, cfg)
        .await
        .context("transcode: failed to report completion to control plane")?;

    info!(clip_id = %payload.clip_id, "transcode: job complete");
    Ok(())
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Build the FFmpeg filter_complex string.
/// Returns an empty string if no filters are needed.
fn build_filter_graph(
    payload:    &ClipTranscodePayload,
    logo_path:  &Option<PathBuf>,
) -> String {
    let mut filters: Vec<String> = Vec::new();
    let mut last_label = "[0:v]".to_string();

    // 1. Scale / aspect ratio
    if let Some(ref res) = payload.resolution {
        let scale = format!(
            "{}scale={}:{}:force_original_aspect_ratio=decrease,pad={}:{}:(ow-iw)/2:(oh-ih)/2[scaled]",
            last_label, res.width, res.height, res.width, res.height
        );
        filters.push(scale);
        last_label = "[scaled]".to_string();
    } else if let Some(ref crop) = payload.crop_filter {
        // crop=w:h:x:y
        let crop_f = format!("{}{}[cropped]", last_label, crop);
        filters.push(crop_f);
        last_label = "[cropped]".to_string();
    } else if let Some(ref ar) = payload.aspect_ratio {
        match ar.as_str() {
            "9:16" => {
                // Center-crop to 9:16 aspect ratio and scale to standard 720x1280 vertical video with SAR 1:1
                let crop_scale = format!(
                    "{}crop='trunc(ih*9/32)*2':'ih':(iw-ow)/2:0,scale=720:1280:flags=lanczos,setsar=1[aspect_out]",
                    last_label
                );
                filters.push(crop_scale);
                last_label = "[aspect_out]".to_string();
            }
            "1:1" => {
                // Center-crop to 1:1 aspect ratio and scale to 1080x1080 square video with SAR 1:1
                let crop_scale = format!(
                    "{}crop='ih':'ih':(iw-ow)/2:0,scale=1080:1080:flags=lanczos,setsar=1[aspect_out]",
                    last_label
                );
                filters.push(crop_scale);
                last_label = "[aspect_out]".to_string();
            }
            "4:3" => {
                let crop_scale = format!(
                    "{}crop='trunc(ih*4/6)*2':'ih':(iw-ow)/2:0,scale=1440:1080:flags=lanczos,setsar=1[aspect_out]",
                    last_label
                );
                filters.push(crop_scale);
                last_label = "[aspect_out]".to_string();
            }
            _ => {
                // 16:9 or default — keep source
            }
        }
    }

    // 2. Logo / Watermark overlay
    if logo_path.is_some() {
        let pos = match payload.logo_position.as_deref().unwrap_or("bottom_right") {
            "top_left"     => "20:20",
            "top_right"    => "main_w-overlay_w-20:20",
            "bottom_left"  => "20:main_h-overlay_h-20",
            _              => "main_w-overlay_w-20:main_h-overlay_h-20", // bottom_right
        };
        let overlay = format!(
            "{}[1:v]overlay={}[logo_out]",
            last_label, pos
        );
        filters.push(overlay);
        last_label = "[logo_out]".to_string();
    } else if let Some(ref logo_txt) = payload.logo_key {
        let badge_text = logo_txt.trim_start_matches("text:").trim();
        if !badge_text.is_empty() {
            let (x_pos, y_pos) = match payload.logo_position.as_deref().unwrap_or("top_right") {
                "top_left"     => ("24", "24"),
                "top_right"    => ("w-text_w-24", "24"),
                "bottom_left"  => ("24", "h-text_h-24"),
                _              => ("w-text_w-24", "h-text_h-24"), // bottom_right
            };
            let font_arg = if std::path::Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").exists() {
                ":fontfile=/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
            } else {
                ""
            };
            let escaped = badge_text.replace('\\', "\\\\").replace('\'', "'\\\\''").replace(':', "\\:");
            let wm = format!(
                "{}drawtext=text='{}':fontsize=20:fontcolor=white@0.9:x={}:y={}:box=1:boxcolor=black@0.6:boxborderw=6{}[wm_out]",
                last_label, escaped, x_pos, y_pos, font_arg
            );
            filters.push(wm);
            last_label = "[wm_out]".to_string();
        }
    }

    // 3. Text overlay (Captions / Headlines)
    if let Some(ref text) = payload.text_overlay {
        let drawtext = build_drawtext(text, &last_label);
        filters.push(drawtext);
        last_label = "[text_out]".to_string();
    }

    if filters.is_empty() {
        return String::new();
    }

    // Rename the last label to [vout] for the -map argument
    let last = filters.last_mut().unwrap();
    *last = last.replace(&last_label, "[vout]");

    filters.join(";")
}

fn build_drawtext(text: &TextOverlay, input_label: &str) -> String {
    let y_expr = match text.position.as_str() {
        "top"    => "h*0.08",
        "center" => "(h-text_h)/2",
        _        => "h*0.82", // bottom
    };

    let font_arg = if std::path::Path::new("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf").exists() {
        ":fontfile=/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
    } else {
        ""
    };

    let font_size = if text.font_size > 0 { text.font_size } else { 36 };
    let color = if !text.color.is_empty() { &text.color } else { "white" };
    let opacity = if text.background_opacity > 0.0 { text.background_opacity } else { 0.7 };
    let escaped = text.text.replace('\\', "\\\\").replace('\'', "'\\\\''").replace(':', "\\:");

    format!(
        "{}drawtext=text='{}':fontsize={}:fontcolor={}:x=(w-text_w)/2:y={}:box=1:boxcolor=black@{}:boxborderw=8{}[text_out]",
        input_label,
        escaped,
        font_size,
        color,
        y_expr,
        opacity,
        font_arg,
    )
}

fn encoder_args(preset: &VideoPreset) -> (&'static str, Vec<&'static str>) {
    match preset {
        VideoPreset::H264Baseline => ("libx264", vec!["-profile:v", "baseline", "-preset", "faster"]),
        VideoPreset::H264High     => ("libx264", vec!["-profile:v", "high",     "-preset", "faster"]),
        VideoPreset::H265         => ("libx265", vec!["-preset", "faster"]),
        VideoPreset::Vp9          => ("libvpx-vp9", vec!["-deadline", "realtime", "-cpu-used", "4"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::types::Resolution;
    use uuid::Uuid;

    #[test]
    fn test_encoder_args_presets() {
        let (codec, args) = encoder_args(&VideoPreset::H264Baseline);
        assert_eq!(codec, "libx264");
        assert!(args.contains(&"baseline"));

        let (codec, args) = encoder_args(&VideoPreset::H264High);
        assert_eq!(codec, "libx264");
        assert!(args.contains(&"high"));

        let (codec, _args) = encoder_args(&VideoPreset::H265);
        assert_eq!(codec, "libx265");

        let (codec, _args) = encoder_args(&VideoPreset::Vp9);
        assert_eq!(codec, "libvpx-vp9");
    }

    #[test]
    fn test_drawtext_escapes_single_quotes_and_colons() {
        let text = TextOverlay {
            text: "Hello: World's Best Stream".to_string(),
            position: "bottom".to_string(),
            font_size: 32,
            color: "white".to_string(),
            background_opacity: 0.8,
        };
        let res = build_drawtext(&text, "[0:v]");
        assert!(res.contains(r"Hello\: World'\\''s Best Stream"));
        assert!(res.contains("fontsize=32"));
        assert!(res.contains("fontcolor=white"));
        assert!(res.contains("y=h*0.82"));
        assert!(res.ends_with("[text_out]"));
    }

    #[test]
    fn test_drawtext_position_top_and_center() {
        let top = TextOverlay {
            text: "Title".to_string(),
            position: "top".to_string(),
            font_size: 24,
            color: "yellow".to_string(),
            background_opacity: 0.5,
        };
        assert!(build_drawtext(&top, "[in]").contains("y=h*0.08"));

        let center = TextOverlay {
            text: "Center".to_string(),
            position: "center".to_string(),
            font_size: 24,
            color: "white".to_string(),
            background_opacity: 0.5,
        };
        assert!(build_drawtext(&center, "[in]").contains("y=(h-text_h)/2"));
    }

    #[test]
    fn test_build_filter_graph_resolution_scaling() {
        let payload = ClipTranscodePayload {
            clip_id: Uuid::new_v4(),
            organization_id: Uuid::new_v4(),
            source_path: "/input.mp4".to_string(),
            output_key: "org/clips/clip.mp4".to_string(),
            resolution: Some(Resolution { width: 1080, height: 1920 }),
            aspect_ratio: Some("9:16".to_string()),
            crop_filter: None,
            logo_key: None,
            logo_position: None,
            text_overlay: None,
            video_preset: VideoPreset::H264High,
            crf: 23,
            audio_bitrate_kbps: 128,
            source_audio_codec: None,
            source_audio_sample_rate: None,
            generate_thumbnail: false,
        };
        let graph = build_filter_graph(&payload, &None);
        assert!(graph.contains("scale=1080:1920"));
        assert!(graph.contains("pad=1080:1920:(ow-iw)/2:(oh-ih)/2"));
        assert!(graph.ends_with("[vout]"));
    }

    #[test]
    fn test_build_filter_graph_with_crop_and_logo() {
        let payload = ClipTranscodePayload {
            clip_id: Uuid::new_v4(),
            organization_id: Uuid::new_v4(),
            source_path: "/input.mp4".to_string(),
            output_key: "org/clips/clip.mp4".to_string(),
            resolution: None,
            aspect_ratio: None,
            crop_filter: Some("crop=720:1280:100:200".to_string()),
            logo_key: Some("logo.png".to_string()),
            logo_position: Some("top_right".to_string()),
            text_overlay: None,
            video_preset: VideoPreset::H264High,
            crf: 23,
            audio_bitrate_kbps: 128,
            source_audio_codec: None,
            source_audio_sample_rate: None,
            generate_thumbnail: false,
        };
        let logo_path = Some(PathBuf::from("/tmp/logo.png"));
        let graph = build_filter_graph(&payload, &logo_path);
        assert!(graph.contains("[0:v]crop=720:1280:100:200[cropped]"));
        assert!(graph.contains("[cropped][1:v]overlay=main_w-overlay_w-20:20[vout]"));
    }
}
