//! FFmpeg command builder.
//!
//! Provides a fluent builder for constructing FFmpeg `std::process::Command` invocations.
//! All arguments are passed as explicit `arg()` calls — never via shell string interpolation.
//! This prevents command injection regardless of the content of job payloads.

use std::path::Path;
use std::process::Command;

/// Fluent builder for FFmpeg command invocations.
pub struct FfmpegCommand {
    binary: String,
    args: Vec<String>,
}

impl FfmpegCommand {
    /// Create a new builder for the given FFmpeg binary path.
    pub fn new(binary_path: &str) -> Self {
        Self {
            binary: binary_path.to_string(),
            args: vec![
                "-hide_banner".to_string(),
                "-loglevel".to_string(), "warning".to_string(),
            ],
        }
    }

    /// Seek to a timestamp before reading the input (fast seek, before -i).
    pub fn seek(mut self, seconds: f64) -> Self {
        self.args.push("-ss".to_string());
        self.args.push(seconds.to_string());
        self
    }

    /// Add an input file or URL.
    pub fn input(mut self, path: &str) -> Self {
        self.args.push("-i".to_string());
        self.args.push(path.to_string());
        self
    }

    /// Add a concat demuxer input file.
    pub fn concat_input(mut self, list_file: &Path) -> Self {
        self.args.push("-f".to_string());
        self.args.push("concat".to_string());
        self.args.push("-safe".to_string());
        self.args.push("0".to_string());
        self.args.push("-i".to_string());
        self.args.push(list_file.to_string_lossy().to_string());
        self
    }

    /// Stream copy (no re-encoding) for all streams.
    pub fn stream_copy(mut self) -> Self {
        self.args.push("-c".to_string());
        self.args.push("copy".to_string());
        self
    }

    /// Set video codec.
    pub fn video_codec(mut self, codec: &str) -> Self {
        self.args.push("-c:v".to_string());
        self.args.push(codec.to_string());
        self
    }

    /// Set audio codec.
    pub fn audio_codec(mut self, codec: &str) -> Self {
        self.args.push("-c:a".to_string());
        self.args.push(codec.to_string());
        self
    }

    /// Set video bitrate in kbps.
    pub fn video_bitrate_kbps(mut self, kbps: u32) -> Self {
        self.args.push("-b:v".to_string());
        self.args.push(format!("{}k", kbps));
        self
    }

    /// Extract a specific number of video frames.
    pub fn frames_video(mut self, count: u32) -> Self {
        self.args.push("-vframes".to_string());
        self.args.push(count.to_string());
        self
    }

    /// Set video quality (lower = better, 2 is near-lossless for JPEG).
    pub fn quality_video(mut self, q: u32) -> Self {
        self.args.push("-q:v".to_string());
        self.args.push(q.to_string());
        self
    }

    /// Apply a filtergraph (filter_complex).
    pub fn filter_complex(mut self, filter: &str) -> Self {
        self.args.push("-filter_complex".to_string());
        self.args.push(filter.to_string());
        self
    }

    /// Scale video to target dimensions.
    pub fn scale(mut self, width: u32, height: u32) -> Self {
        self.args.push("-vf".to_string());
        self.args.push(format!("scale={}:{}", width, height));
        self
    }

    /// Force output container format.
    pub fn format(mut self, fmt: &str) -> Self {
        self.args.push("-f".to_string());
        self.args.push(fmt.to_string());
        self
    }

    /// Overwrite output without prompting.
    pub fn overwrite(mut self) -> Self {
        self.args.push("-y".to_string());
        self
    }

    /// Set the output file path (must be last before `.build()`).
    pub fn output(mut self, path: &str) -> Self {
        self.args.push(path.to_string());
        self
    }

    /// Build the `std::process::Command`.
    ///
    /// Note: This does NOT execute the command. Call `.spawn()` or `.output()` on the
    /// returned `Command` to actually run FFmpeg.
    pub fn build(self) -> Command {
        let mut cmd = Command::new(&self.binary);
        cmd.args(&self.args);
        cmd
    }
}
