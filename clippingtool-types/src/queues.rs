//! Redis queue name constants.
//!
//! These constants are the single source of truth for queue names. Both the API
//! (which enqueues) and workers (which consume) must use these constants — never
//! hardcode queue name strings.

/// Stream copy jobs: concat TS segments with `-c copy` (no re-encoding).
/// These are fast and cheap — prioritize over transcode jobs.
pub const QUEUE_CLIP_COPY: &str = "clip-copy";

/// Full transcode jobs: decode → filter → encode.
/// Used when the clip requires crop, scale, branding, or aspect ratio change.
pub const QUEUE_CLIP_TRANSCODE: &str = "clip-transcode";

/// Thumbnail extraction: single frame from a video asset.
pub const QUEUE_THUMBNAIL: &str = "thumbnail";

/// General media processing: batch operations, format conversion, etc.
pub const QUEUE_MEDIA_PROCESSING: &str = "media-processing";

/// Publishing jobs: RTMP push to YouTube, Facebook, or custom destinations.
pub const QUEUE_PUBLISHING: &str = "publishing";

/// Dead-letter queue suffix. Append to any queue name for its dead-letter queue.
/// Example: "clip-copy:dead"
pub const DEAD_LETTER_SUFFIX: &str = ":dead";

/// All queue names in a single slice — useful for worker startup logging.
pub const ALL_QUEUES: &[&str] = &[
    QUEUE_CLIP_COPY,
    QUEUE_CLIP_TRANSCODE,
    QUEUE_THUMBNAIL,
    QUEUE_MEDIA_PROCESSING,
    QUEUE_PUBLISHING,
];
