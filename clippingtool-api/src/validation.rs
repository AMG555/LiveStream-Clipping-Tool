//! Input validation helpers.
//!
//! Every handler that accepts user data MUST validate through this module.
//!
//! ## Principles
//!
//! - All validation happens SERVER-SIDE. Browser-side validation is UX only.
//! - Extra / unexpected fields are DROPPED (never reach the DB).
//! - Validated structs carry only the fields the handler is allowed to write.
//! - No user may set their own: role, status, plan_tier, organization_id,
//!   created_by, id, created_at, updated_at, version, or any credential field.
//!
//! ## Field allowlists per resource
//!
//! | Resource     | User-settable fields                                         |
//! |--------------|--------------------------------------------------------------|
//! | stream       | name (1-128 chars, printable)                                |
//! | clip (range) | title (1-200 chars), start_time, end_time (wall-clock UTC)   |
//! | clip (last-n)| title (1-200 chars), source_stream_id, duration_secs         |
//! | clip marker  | label (optional), source_stream_id                           |
//! | asset upload | filename (1-255), content_type (allowlisted), size_bytes     |
//! | destination  | name (1-128), platform (allowlisted enum)                    |
//! | branding     | name (1-128), config (JSONB, max 64KB)                       |
//! | user profile | display_name (1-120 chars)                                   |

use serde::Deserialize;
use validator::Validate;

use crate::errors::AppError;

// ── Re-export ─────────────────────────────────────────────────────────────────

/// Run validator::Validate on a struct, mapping errors to AppError::Validation.
pub fn validate<T: Validate>(input: &T) -> Result<(), AppError> {
    input.validate().map_err(|e| {
        // Build a human-readable summary — never include internal field paths
        // that could expose schema details to clients.
        let msg = e
            .field_errors()
            .into_iter()
            .flat_map(|(field, errors)| {
                errors.iter().map(move |err| {
                    format!(
                        "{}: {}",
                        field,
                        err.message
                            .as_deref()
                            .unwrap_or("invalid value")
                    )
                })
            })
            .collect::<Vec<_>>()
            .join("; ");
        AppError::Validation(if msg.is_empty() { "invalid input".to_string() } else { msg })
    })
}

// ── Stream ─────────────────────────────────────────────────────────────────────

/// Allowlisted fields for creating a stream (channel).
///
/// Fields NOT in this struct (org_id, created_by, stream_key, status, etc.)
/// are never accepted from user input — they are set by the handler.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateStreamInput {
    /// Channel display name. Printable ASCII/Unicode, no angle brackets.
    #[validate(length(min = 1, max = 128, message = "name must be 1-128 characters"))]
    #[validate(custom(function = "no_html"))]
    pub name: String,
}

/// Allowlisted fields for updating a stream.
/// Only `name` may be changed by the user.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateStreamInput {
    #[validate(length(min = 1, max = 128, message = "name must be 1-128 characters"))]
    #[validate(custom(function = "no_html"))]
    pub name: String,
}

// ── Clip ──────────────────────────────────────────────────────────────────────

/// Legacy offset-based input — kept for backward compatibility.
/// New code should use `CreateClipRangeInput` (wall-clock UTC timestamps).
#[derive(Debug, Deserialize, Validate)]
#[validate(schema(function = "validate_clip_offsets"))]
pub struct CreateClipInput {
    #[validate(length(min = 1, max = 200, message = "title must be 1-200 characters"))]
    #[validate(custom(function = "no_html"))]
    pub title: String,

    /// Must reference an asset OR a stream — validated at service layer.
    pub source_asset_id:  Option<uuid::Uuid>,
    pub source_stream_id: Option<uuid::Uuid>,

    /// Millisecond offsets — must be ≥ 0, end > start.
    #[validate(range(min = 0, message = "start_offset_ms must be ≥ 0"))]
    pub start_offset_ms: i64,

    /// Must be greater than `start_offset_ms`.
    #[validate(range(min = 1, message = "end_offset_ms must be > 0"))]
    pub end_offset_ms: i64,
}

fn validate_clip_offsets(input: &CreateClipInput) -> Result<(), validator::ValidationError> {
    if input.end_offset_ms <= input.start_offset_ms {
        let mut err = validator::ValidationError::new("clip_offsets");
        err.message = Some("end_offset_ms must be greater than start_offset_ms".into());
        return Err(err);
    }
    Ok(())
}

/// Mode 1: wall-clock range clip (POST /v1/clips).
///
/// The start_time and end_time are wall-clock UTC ISO-8601 timestamps.
/// They are used to resolve recording segments from the DVR index.
#[derive(Debug, Deserialize, Validate)]
#[validate(schema(function = "validate_clip_range_times"))]
pub struct CreateClipRangeInput {
    #[validate(length(min = 1, max = 200, message = "title must be 1-200 characters"))]
    #[validate(custom(function = "no_html"))]
    pub title: String,

    /// The stream to clip from. Exactly one of source_stream_id or source_asset_id required.
    pub source_stream_id: Option<uuid::Uuid>,
    /// Pre-uploaded video asset (Mode 5 / export from asset).
    pub source_asset_id:  Option<uuid::Uuid>,

    /// Wall-clock UTC start time. ISO 8601 (e.g. "2024-01-15T10:25:00Z").
    /// Must be in the past.
    pub start_time: chrono::DateTime<chrono::Utc>,

    /// Wall-clock UTC end time. Must be after start_time and in the past.
    pub end_time: chrono::DateTime<chrono::Utc>,
}

fn validate_clip_range_times(input: &CreateClipRangeInput) -> Result<(), validator::ValidationError> {
    if input.end_time <= input.start_time {
        let mut err = validator::ValidationError::new("clip_range_times");
        err.message = Some("end_time must be after start_time".into());
        return Err(err);
    }
    Ok(())
}

/// Mode 2: "clip last N seconds" input (POST /v1/clips/last-n).
///
/// The API calculates start_time = now() - duration_secs - 1s,
/// end_time = now() - 1s and resolves segments automatically.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateClipLastNInput {
    #[validate(length(min = 1, max = 200, message = "title must be 1-200 characters"))]
    #[validate(custom(function = "no_html"))]
    pub title: String,

    /// The stream to clip from.
    pub source_stream_id: uuid::Uuid,

    /// How many seconds back from now to clip. Min: 5. Max: 14400 (4 hours).
    #[validate(range(min = 5, max = 14400, message = "duration_secs must be 5–14400"))]
    pub duration_secs: u32,
}

/// Mode 3: mark-start input (POST /v1/clips/markers).
///
/// Records the current wall-clock time as the in-point for a future clip.
/// Returns a marker_id that must be used with Mode 4 (marker stop).
#[derive(Debug, Deserialize, Validate)]
pub struct CreateMarkerInput {
    /// Optional human-readable label for this marker.
    #[validate(length(min = 1, max = 200, message = "label must be 1-200 characters"))]
    #[validate(custom(function = "opt_no_html"))]
    pub label: Option<String>,

    /// The live stream being marked.
    pub source_stream_id: uuid::Uuid,
}

/// Mode 4: marker stop input (POST /v1/clips/markers/:id/stop).
///
/// Closes the open marker and optionally immediately creates a clip job.
#[derive(Debug, Deserialize, Validate)]
pub struct StopMarkerInput {
    /// Clip title (required to create clip on stop).
    #[validate(length(min = 1, max = 200, message = "title must be 1-200 characters"))]
    #[validate(custom(function = "no_html"))]
    pub title: String,

    /// If true, immediately enqueue a ClipCopy job after closing the marker.
    /// If false, only close the marker (clip can be created manually later).
    #[serde(default = "default_true")]
    pub create_clip: bool,

    /// If true, use the high-priority copy queue.
    #[serde(default)]
    pub high_priority: bool,
}

fn default_true() -> bool { true }

/// Allowed patch fields on an existing clip. `status`, `version`, `output_key`
/// are NEVER user-settable.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateClipInput {
    #[validate(length(min = 1, max = 200, message = "title must be 1-200 characters"))]
    #[validate(custom(function = "opt_no_html"))]
    pub title: Option<String>,
}

// ── Asset upload ──────────────────────────────────────────────────────────────

/// These are the only fields accepted from the browser for upload-url generation.
/// The storage_key, asset_id, status fields are ALL generated server-side.
#[derive(Debug, Deserialize, Validate)]
pub struct RequestUploadUrlInput {
    /// Original filename — used for display only. The storage key is a UUID.
    #[validate(length(min = 1, max = 255, message = "filename must be 1-255 characters"))]
    pub filename: String,

    /// MIME type declared by client. Validated against `ALLOWED_VIDEO_TYPES`.
    #[validate(length(min = 1, max = 127))]
    #[validate(custom(function = "allowed_video_mime"))]
    pub content_type: String,

    /// File size in bytes. Max 20 GiB.
    #[validate(range(min = 1_i64, max = 21_474_836_480_i64, message = "size_bytes must be 1 byte – 20 GiB"))]
    pub size_bytes: i64,
}

// ── Destination ───────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, Validate)]
pub struct CreateDestinationInput {
    #[validate(length(min = 1, max = 128, message = "name must be 1-128 characters"))]
    #[validate(custom(function = "no_html"))]
    pub name: String,

    /// Must be one of the allowlisted platform values.
    #[validate(custom(function = "allowed_platform"))]
    pub platform: String,
}

// ── Branding preset ───────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, Validate)]
pub struct CreateBrandingPresetInput {
    #[validate(length(min = 1, max = 128, message = "name must be 1-128 characters"))]
    #[validate(custom(function = "no_html"))]
    pub name: String,

    /// Arbitrary JSONB config for branding parameters.
    /// Serialized size capped at 64 KiB at service layer.
    pub config: serde_json::Value,
}

// ── User profile ──────────────────────────────────────────────────────────────

/// The ONLY field a user may change on their own profile.
/// Users may NOT change: email, role, status, auth_user_id, id.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateUserProfileInput {
    #[validate(length(min = 1, max = 120, message = "display_name must be 1-120 characters"))]
    #[validate(custom(function = "opt_no_html"))]
    pub display_name: Option<String>,
}

// ── Custom validators ─────────────────────────────────────────────────────────

/// Reject strings containing `<` or `>` — prevents HTML/script injection
/// in content that may eventually be rendered in a browser context.
/// Used on required `String` fields.
pub fn no_html(value: &str) -> Result<(), validator::ValidationError> {
    if value.contains('<') || value.contains('>') {
        let mut err = validator::ValidationError::new("no_html");
        err.message = Some("value must not contain HTML characters (< >)".into());
        return Err(err);
    }
    Ok(())
}

/// Same as `no_html` but for optional `Option<String>` fields.
/// In validator 0.17, custom validators on `Option<T>` receive `&Option<T>`.
pub fn opt_no_html(value: &Option<String>) -> Result<(), validator::ValidationError> {
    match value {
        Some(v) => no_html(v.as_str()),
        None    => Ok(()),
    }
}

/// Reject MIME types that are not in the video allowlist.
pub fn allowed_video_mime(value: &str) -> Result<(), validator::ValidationError> {
    const ALLOWED: &[&str] = &[
        "video/mp4",
        "video/quicktime",
        "video/webm",
        "video/x-matroska",
    ];
    if !ALLOWED.contains(&value) {
        let mut err = validator::ValidationError::new("allowed_video_mime");
        err.message = Some(
            "content_type must be one of: video/mp4, video/quicktime, video/webm, video/x-matroska".into()
        );
        return Err(err);
    }
    Ok(())
}

/// Reject destination platforms not in the allowlist.
pub fn allowed_platform(value: &str) -> Result<(), validator::ValidationError> {
    const ALLOWED: &[&str] = &["youtube", "facebook", "twitch", "rtmp_custom"];
    if !ALLOWED.contains(&value) {
        let mut err = validator::ValidationError::new("allowed_platform");
        err.message = Some(
            "platform must be one of: youtube, facebook, twitch, rtmp_custom".into()
        );
        return Err(err);
    }
    Ok(())
}

/// Reject org roles not in the allowlist.
/// Prevents privilege escalation via crafted role strings.
pub fn valid_org_role(value: &str) -> Result<(), validator::ValidationError> {
    const ALLOWED: &[&str] = &["owner", "administrator", "editor", "publisher"];
    if !ALLOWED.contains(&value) {
        let mut err = validator::ValidationError::new("valid_org_role");
        err.message = Some(
            "role must be one of: owner, administrator, editor, publisher".into()
        );
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_name_rejects_html() {
        let input = CreateStreamInput { name: "<script>alert(1)</script>".to_string() };
        assert!(validate(&input).is_err());
    }

    #[test]
    fn stream_name_rejects_empty() {
        let input = CreateStreamInput { name: "".to_string() };
        assert!(validate(&input).is_err());
    }

    #[test]
    fn stream_name_rejects_too_long() {
        let input = CreateStreamInput { name: "a".repeat(129) };
        assert!(validate(&input).is_err());
    }

    #[test]
    fn stream_name_accepts_valid() {
        let input = CreateStreamInput { name: "My Channel 01".to_string() };
        assert!(validate(&input).is_ok());
    }

    #[test]
    fn mime_rejects_unknown() {
        let input = RequestUploadUrlInput {
            filename: "test.avi".to_string(),
            content_type: "video/x-avi".to_string(),
            size_bytes: 1024,
        };
        assert!(validate(&input).is_err());
    }

    #[test]
    fn mime_accepts_valid() {
        let input = RequestUploadUrlInput {
            filename: "test.mp4".to_string(),
            content_type: "video/mp4".to_string(),
            size_bytes: 1024,
        };
        assert!(validate(&input).is_ok());
    }

    #[test]
    fn upload_rejects_zero_size() {
        let input = RequestUploadUrlInput {
            filename: "test.mp4".to_string(),
            content_type: "video/mp4".to_string(),
            size_bytes: 0,
        };
        assert!(validate(&input).is_err());
    }

    #[test]
    fn platform_rejects_unknown() {
        let input = CreateDestinationInput {
            name: "My Stream".to_string(),
            platform: "custom".to_string(),  // old stale value, no longer allowed
        };
        assert!(validate(&input).is_err());
    }

    #[test]
    fn platform_accepts_rtmp_custom() {
        let input = CreateDestinationInput {
            name: "My RTMP".to_string(),
            platform: "rtmp_custom".to_string(),
        };
        assert!(validate(&input).is_ok());
    }

    #[test]
    fn platform_accepts_twitch() {
        let input = CreateDestinationInput {
            name: "My Twitch".to_string(),
            platform: "twitch".to_string(),
        };
        assert!(validate(&input).is_ok());
    }
}
