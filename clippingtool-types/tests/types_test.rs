use chrono::{TimeZone, Utc};
use clippingtool_types::{
    api::{ApiError, ApiErrorResponse, ApiResponse, PaginatedResponse, PaginationMeta},
    errors::ErrorCode,
    ids::{AssetId, ClipId, ClipVersionId, DestinationId, JobId, MediaNodeId, OrganizationId, RecordingId, StreamId, UserId, WorkerId},
    jobs::{
        clip_copy::ClipCopyJob,
        clip_transcode::{ClipTranscodeJob, TranscodeOptions},
        media_processing::{MediaProcessingJob, ProcessingOperation},
        publishing::PublishingJob,
        thumbnail::ThumbnailJob,
        JobPayload, JobPriority,
    },
    queues::*,
};
use serde_json::json;
use uuid::Uuid;

#[test]
fn test_all_id_types_create_and_serialize_transparently() {
    let raw = Uuid::new_v4();
    let org_id = OrganizationId(raw);
    let stream_id = StreamId(raw);
    let clip_id = ClipId(raw);
    let user_id = UserId(raw);
    let worker_id = WorkerId(raw);
    let node_id = MediaNodeId(raw);
    let job_id = JobId(raw);
    let asset_id = AssetId(raw);
    let rec_id = RecordingId(raw);
    let ver_id = ClipVersionId(raw);
    let dest_id = DestinationId(raw);

    assert_eq!(org_id.inner(), raw);
    assert_eq!(stream_id.inner(), raw);
    assert_eq!(clip_id.inner(), raw);
    assert_eq!(user_id.inner(), raw);
    assert_eq!(worker_id.inner(), raw);
    assert_eq!(node_id.inner(), raw);
    assert_eq!(job_id.inner(), raw);
    assert_eq!(asset_id.inner(), raw);
    assert_eq!(rec_id.inner(), raw);
    assert_eq!(ver_id.inner(), raw);
    assert_eq!(dest_id.inner(), raw);

    // Serialization should be transparent UUID string
    let serialized = serde_json::to_string(&org_id).unwrap();
    assert_eq!(serialized, format!("\"{}\"", raw));

    // Deserialization round-trip
    let deserialized: OrganizationId = serde_json::from_str(&serialized).unwrap();
    assert_eq!(deserialized, org_id);

    // Default trait generates non-nil UUID
    let def = OrganizationId::default();
    assert_ne!(def.inner(), Uuid::nil());
}

#[test]
fn test_queue_constants_and_all_queues_slice() {
    assert_eq!(QUEUE_CLIP_COPY, "clip-copy");
    assert_eq!(QUEUE_CLIP_TRANSCODE, "clip-transcode");
    assert_eq!(QUEUE_THUMBNAIL, "thumbnail");
    assert_eq!(QUEUE_MEDIA_PROCESSING, "media-processing");
    assert_eq!(QUEUE_PUBLISHING, "publishing");
    assert_eq!(DEAD_LETTER_SUFFIX, ":dead");

    assert!(ALL_QUEUES.contains(&QUEUE_CLIP_COPY));
    assert!(ALL_QUEUES.contains(&QUEUE_CLIP_TRANSCODE));
    assert!(ALL_QUEUES.contains(&QUEUE_THUMBNAIL));
    assert!(ALL_QUEUES.contains(&QUEUE_MEDIA_PROCESSING));
    assert!(ALL_QUEUES.contains(&QUEUE_PUBLISHING));
    assert_eq!(ALL_QUEUES.len(), 5);
}

#[test]
fn test_clip_copy_job_creation_and_serialization() {
    let org_id = OrganizationId::new();
    let clip_id = ClipId::new();
    let ver_id = ClipVersionId::new();
    let rec_id = RecordingId::new();
    let stream_id = StreamId::new();
    let start = Utc.with_ymd_and_hms(2026, 9, 29, 12, 0, 0).unwrap();
    let end = Utc.with_ymd_and_hms(2026, 9, 29, 12, 5, 0).unwrap();
    let key = format!("org/{}/clips/{}/output.mp4", org_id, clip_id);

    let job = ClipCopyJob::new(
        org_id,
        clip_id,
        ver_id,
        rec_id,
        stream_id,
        start,
        end,
        key.clone(),
    );

    assert_eq!(job.organization_id, org_id);
    assert_eq!(job.clip_id, clip_id);
    assert_eq!(job.clip_version_id, ver_id);
    assert_eq!(job.recording_id, rec_id);
    assert_eq!(job.stream_id, stream_id);
    assert_eq!(job.start_time, start);
    assert_eq!(job.end_time, end);
    assert_eq!(job.output_r2_key, key);
    assert_eq!(job.priority, JobPriority::High);
    assert_eq!(job.attempt, 0);

    // Serialization round-trip
    let json_val = serde_json::to_value(&job).unwrap();
    assert_eq!(json_val["priority"], "high");
    assert_eq!(json_val["attempt"], 0);

    let decoded: ClipCopyJob = serde_json::from_value(json_val).unwrap();
    assert_eq!(decoded.id, job.id);
    assert_eq!(decoded.output_r2_key, job.output_r2_key);
}

#[test]
fn test_clip_transcode_job_with_all_options() {
    let org_id = OrganizationId::new();
    let clip_id = ClipId::new();
    let ver_id = ClipVersionId::new();
    let rec_id = RecordingId::new();
    let stream_id = StreamId::new();
    let start = Utc.with_ymd_and_hms(2026, 9, 29, 14, 0, 0).unwrap();
    let end = Utc.with_ymd_and_hms(2026, 9, 29, 14, 1, 30).unwrap();

    let options = TranscodeOptions {
        aspect_ratio: Some("9:16".to_string()),
        width: Some(1080),
        height: Some(1920),
        crop: Some([420, 0, 1080, 1920]),
        branding_preset_id: Some("preset_watermark_v1".to_string()),
        video_bitrate_kbps: Some(4500),
        audio_bitrate_kbps: Some(192),
    };

    let job = ClipTranscodeJob {
        id: JobId::new(),
        organization_id: org_id,
        clip_id,
        clip_version_id: ver_id,
        recording_id: rec_id,
        stream_id,
        start_time: start,
        end_time: end,
        output_r2_key: "org/test/clip.mp4".to_string(),
        options: options.clone(),
        priority: JobPriority::Normal,
        enqueued_at: Utc::now(),
        attempt: 1,
    };

    let val = serde_json::to_value(&job).unwrap();
    assert_eq!(val["priority"], "normal");
    assert_eq!(val["options"]["aspect_ratio"], "9:16");
    assert_eq!(val["options"]["width"], 1080);
    assert_eq!(val["options"]["height"], 1920);
    assert_eq!(val["options"]["crop"], json!([420, 0, 1080, 1920]));
    assert_eq!(val["options"]["branding_preset_id"], "preset_watermark_v1");

    let decoded: ClipTranscodeJob = serde_json::from_value(val).unwrap();
    assert_eq!(decoded.options.aspect_ratio, Some("9:16".to_string()));
    assert_eq!(decoded.options.crop, Some([420, 0, 1080, 1920]));
    assert_eq!(decoded.attempt, 1);
}

#[test]
fn test_job_payload_discriminated_union() {
    let copy_job = ClipCopyJob::new(
        OrganizationId::new(),
        ClipId::new(),
        ClipVersionId::new(),
        RecordingId::new(),
        StreamId::new(),
        Utc::now(),
        Utc::now(),
        "key.mp4".into(),
    );

    let payload = JobPayload::ClipCopy(copy_job.clone());
    let serialized = serde_json::to_value(&payload).unwrap();

    assert_eq!(serialized["type"], "clip_copy");
    assert_eq!(serialized["output_r2_key"], "key.mp4");

    let decoded: JobPayload = serde_json::from_value(serialized).unwrap();
    match decoded {
        JobPayload::ClipCopy(j) => assert_eq!(j.id, copy_job.id),
        _ => panic!("wrong variant"),
    }
}

#[test]
fn test_api_envelope_success_and_error() {
    #[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
    struct Data {
        name: String,
        count: u32,
    }

    let success = ApiResponse::new(Data {
        name: "Test Stream".into(),
        count: 42,
    });
    let json_success = serde_json::to_value(&success).unwrap();
    assert_eq!(json_success["data"]["name"], "Test Stream");
    assert_eq!(json_success["data"]["count"], 42);

    let err = ApiError::new(ErrorCode::ValidationError, "Invalid email format")
        .with_details(json!({ "field": "email" }));
    let err_resp = ApiErrorResponse { error: err };
    let json_err = serde_json::to_value(&err_resp).unwrap();

    assert_eq!(json_err["error"]["code"], "VALIDATION_ERROR");
    assert_eq!(json_err["error"]["message"], "Invalid email format");
    assert_eq!(json_err["error"]["details"]["field"], "email");
}

#[test]
fn test_pagination_meta_calculations() {
    // 100 items with page size 20 = 5 pages
    let meta1 = PaginationMeta::new(1, 20, 100);
    assert_eq!(meta1.total_pages, 5);

    // 101 items with page size 20 = 6 pages
    let meta2 = PaginationMeta::new(1, 20, 101);
    assert_eq!(meta2.total_pages, 6);

    // 0 items = 0 pages
    let meta3 = PaginationMeta::new(1, 20, 0);
    assert_eq!(meta3.total_pages, 0);

    let paginated = PaginatedResponse {
        data: vec!["a", "b"],
        pagination: meta1,
    };
    let json_p = serde_json::to_value(&paginated).unwrap();
    assert_eq!(json_p["data"].as_array().unwrap().len(), 2);
    assert_eq!(json_p["pagination"]["total_pages"], 5);
}

#[test]
fn test_error_code_screaming_snake_case_serialization() {
    assert_eq!(
        serde_json::to_string(&ErrorCode::NoAvailableMediaNode).unwrap(),
        "\"NO_AVAILABLE_MEDIA_NODE\""
    );
    assert_eq!(
        serde_json::to_string(&ErrorCode::SegmentsUnavailable).unwrap(),
        "\"SEGMENTS_UNAVAILABLE\""
    );
    assert_eq!(
        serde_json::to_string(&ErrorCode::VersionConflict).unwrap(),
        "\"VERSION_CONFLICT\""
    );
    assert_eq!(
        serde_json::to_string(&ErrorCode::InsufficientRole).unwrap(),
        "\"INSUFFICIENT_ROLE\""
    );
}

#[test]
fn test_thumbnail_publishing_and_media_processing_jobs() {
    use clippingtool_types::jobs::publishing::PublishingAction;

    let org_id = OrganizationId::new();
    let asset_id = AssetId::new();
    let stream_id = StreamId::new();
    let dest_id = DestinationId::new();

    let thumb_job = ThumbnailJob {
        id: JobId::new(),
        organization_id: org_id,
        asset_id,
        source_r2_key: "org/test/source.mp4".into(),
        timestamp_secs: 15.5,
        output_r2_key: "org/test/thumb.jpg".into(),
        width: 640,
        height: 360,
        priority: JobPriority::Low,
        enqueued_at: Utc::now(),
        attempt: 0,
    };
    let thumb_val = serde_json::to_value(&thumb_job).unwrap();
    assert_eq!(thumb_val["priority"], "low");
    assert_eq!(thumb_val["timestamp_secs"], 15.5);

    let pub_job = PublishingJob {
        id: JobId::new(),
        organization_id: org_id,
        stream_id,
        destination_id: dest_id,
        action: PublishingAction::Start,
        rtmp_url: "rtmp://live.example.com/app".into(),
        stream_key: "secret-key".into(),
        priority: JobPriority::Normal,
        enqueued_at: Utc::now(),
        attempt: 0,
    };
    let pub_val = serde_json::to_value(&pub_job).unwrap();
    assert_eq!(pub_val["priority"], "normal");
    assert_eq!(pub_val["action"], "start");

    let proc_job = MediaProcessingJob {
        id: JobId::new(),
        organization_id: org_id,
        source_r2_key: "input.ts".into(),
        output_r2_key: "output.mp4".into(),
        operations: vec![
            ProcessingOperation::Transcode {
                video_bitrate_kbps: Some(2500),
                audio_bitrate_kbps: Some(192),
                format: "mp4".into(),
            },
            ProcessingOperation::Crop {
                x: 100,
                y: 50,
                width: 1280,
                height: 720,
            },
        ],
        priority: JobPriority::High,
        enqueued_at: Utc::now(),
        attempt: 0,
    };
    let proc_val = serde_json::to_value(&proc_job).unwrap();
    assert_eq!(proc_val["priority"], "high");
    assert_eq!(proc_val["operations"][0]["op"], "transcode");
    assert_eq!(proc_val["operations"][1]["op"], "crop");
}
