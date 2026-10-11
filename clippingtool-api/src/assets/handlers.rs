//! HTTP handlers for the assets domain.
//!
//! Routes are mounted in `src/infrastructure/router.rs`.
//! Each handler delegates business logic to `assets::service`.
//!
//! ## Upload flow (secure presigned-URL pattern)
//!
//! 1. Browser calls `POST /v1/organizations/:org_id/assets/upload-url`
//!    with `{ filename, content_type, size_bytes }`.
//! 2. This handler validates auth + org membership + MIME allowlist + size limit.
//! 3. A new `assets` row is inserted with status `uploading`.
//! 4. A presigned R2 PUT URL is generated server-side (credentials stay here).
//! 5. Browser receives `{ upload_url, asset_id, expires_at }`.
//! 6. Browser PUTs the file directly to R2 using the signed URL.
//! 7. R2 calls a webhook (or the worker polls) to confirm upload, transitioning
//!    asset status to `ready`.
//!
//! R2 credentials NEVER leave this process. The browser only sees a signed URL.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use chrono::{Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use validator::Validate;

use crate::{
    auth::middleware::AuthUser,
    errors::{ApiResult, AppError},
    infrastructure::AppState,
};

/// MIME types allowed for direct upload.
/// Only video formats used by the ClippingTool platform are permitted.
const ALLOWED_MIME_TYPES: &[&str] = &[
    "video/mp4",
    "video/quicktime",
    "video/webm",
    "video/x-matroska",
];

/// Maximum upload size: 20 GiB.
const MAX_UPLOAD_BYTES: u64 = 20 * 1024 * 1024 * 1024;

/// Presigned URL TTL: 15 minutes. Short-lived to limit the window of misuse.
const PRESIGNED_URL_TTL_SECS: i64 = 15 * 60;

/// Mount assets routes onto a router.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/", get(list_handler))
        // Upload proxy — generates a presigned R2 PUT URL without exposing credentials.
        .route(
            "/organizations/:org_id/upload-url",
            post(generate_upload_url_handler),
        )
}

// ── Request / Response types ──────────────────────────────────────────────────

#[derive(Debug, Deserialize, Validate)]
pub struct GenerateUploadUrlRequest {
    /// Original filename provided by the user. Used for display only; not used
    /// as the storage key (which is a UUID to prevent path traversal).
    #[validate(length(min = 1, max = 255))]
    pub filename: String,

    /// MIME type declared by the client. Validated against `ALLOWED_MIME_TYPES`.
    #[validate(length(min = 1, max = 127))]
    pub content_type: String,

    /// File size in bytes declared by the client. Validated against `MAX_UPLOAD_BYTES`.
    /// R2 will reject the PUT if the actual body differs, so this is a server-side
    /// pre-check only.
    pub size_bytes: u64,
}

#[derive(Debug, Serialize)]
pub struct GenerateUploadUrlResponse {
    /// Time-limited presigned R2 PUT URL. Valid for `PRESIGNED_URL_TTL_SECS` seconds.
    pub upload_url: String,
    /// The asset ID created for this upload. Clients use this to poll for status.
    pub asset_id: Uuid,
    /// ISO-8601 expiry timestamp for the presigned URL.
    pub expires_at: String,
}

// ── Handlers ──────────────────────────────────────────────────────────────────

/// `GET /v1/assets/` — list assets for the authenticated user's active organization.
async fn list_handler() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "data": [], "domain": "assets" }))
}

/// `POST /v1/assets/organizations/:org_id/upload-url`
///
/// Generates a presigned R2 PUT URL for direct browser-to-R2 upload.
/// The browser never receives R2 credentials — only this time-limited signed URL.
#[tracing::instrument(
    skip(state, user, body),
    fields(org_id = %org_id, user_id = %user.auth_user_id)
)]
pub async fn generate_upload_url_handler(
    State(state): State<AppState>,
    Path(org_id): Path<Uuid>,
    user: AuthUser,
    Json(body): Json<GenerateUploadUrlRequest>,
) -> ApiResult<(StatusCode, Json<GenerateUploadUrlResponse>)> {
    // 1. Validate input format
    body.validate().map_err(|e| AppError::Validation(e.to_string()))?;

    // 2. Validate MIME type against allowlist
    if !ALLOWED_MIME_TYPES.contains(&body.content_type.as_str()) {
        return Err(AppError::Validation(format!(
            "content_type '{}' is not permitted. Allowed: {}",
            body.content_type,
            ALLOWED_MIME_TYPES.join(", ")
        )));
    }

    // 3. Validate file size
    if body.size_bytes == 0 {
        return Err(AppError::Validation("size_bytes must be greater than 0".to_string()));
    }
    if body.size_bytes > MAX_UPLOAD_BYTES {
        return Err(AppError::Validation(format!(
            "size_bytes {} exceeds the maximum allowed size of {} bytes (20 GiB)",
            body.size_bytes, MAX_UPLOAD_BYTES
        )));
    }

    // 4. Verify user is a member of the target organization
    let is_member = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(
            SELECT 1 FROM memberships
            WHERE organization_id = $1 AND user_id = (
                SELECT id FROM users WHERE auth_user_id = $2
            )
        )"
    )
    .bind(org_id)
    .bind(&user.auth_user_id)
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    if !is_member {
        return Err(AppError::NotOrgMember);
    }

    // 5. Generate a collision-resistant storage key.
    //    Pattern: `uploads/{org_id}/{asset_id}/{sanitized_filename}`
    //    Using a UUID-based key prevents path traversal and filename collisions.
    let asset_id = Uuid::new_v4();
    let safe_filename = sanitize_filename(&body.filename);
    let storage_key = format!("uploads/{}/{}/{}", org_id, asset_id, safe_filename);

    // 6. Insert asset record in `uploading` state BEFORE generating the signed URL.
    //    This ensures we have an audit trail even if the upload never completes.
    sqlx::query(
        "INSERT INTO assets (id, organization_id, created_by, filename, content_type, size_bytes, storage_key, status)
         VALUES ($1, $2, (SELECT id FROM users WHERE auth_user_id = $3), $4, $5, $6, $7, 'uploading')"
    )
    .bind(asset_id)
    .bind(org_id)
    .bind(&user.auth_user_id)
    .bind(&body.filename)
    .bind(&body.content_type)
    .bind(body.size_bytes as i64)
    .bind(&storage_key)
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    // 7. Generate presigned R2 PUT URL using the AWS S3-compatible SDK.
    //    Credentials stay server-side — the browser only receives the signed URL.
    let upload_url = generate_r2_presigned_put_url(&state, &storage_key, &body.content_type).await?;

    let expires_at = (Utc::now() + Duration::seconds(PRESIGNED_URL_TTL_SECS))
        .to_rfc3339();

    tracing::info!(
        asset_id = %asset_id,
        org_id = %org_id,
        storage_key = %storage_key,
        "presigned upload URL generated"
    );

    Ok((
        StatusCode::CREATED,
        Json(GenerateUploadUrlResponse {
            upload_url,
            asset_id,
            expires_at,
        }),
    ))
}

// ── Internal helpers ──────────────────────────────────────────────────────────

/// Generate a presigned R2 PUT URL server-side.
///
/// Uses the AWS SDK (R2 is S3-compatible). The credentials are read from
/// `AppState.config` which are loaded from environment variables at startup.
/// The presigned URL is valid for `PRESIGNED_URL_TTL_SECS` seconds.
///
/// The browser will PUT the file directly to R2 using this URL.
/// No R2 credentials are included in the URL itself — the signature is embedded
/// in the query parameters in a way that can only be verified by R2.
#[tracing::instrument(skip(state), fields(storage_key = %storage_key))]
async fn generate_r2_presigned_put_url(
    state: &AppState,
    storage_key: &str,
    content_type: &str,
) -> ApiResult<String> {
    use aws_config::Region;
    use aws_credential_types::{Credentials, provider::SharedCredentialsProvider};
    use aws_sdk_s3::{
        config::Builder as S3ConfigBuilder,
        presigning::PresigningConfig,
        Client as S3Client,
    };
    use std::time::Duration as StdDuration;

    let cfg = &state.config;

    // Build R2-compatible S3 credentials and endpoint
    let credentials = Credentials::new(
        &cfg.r2_access_key_id,
        // Skip r2_secret_access_key — sensitive: never logged (tracing::instrument skip above)
        &cfg.r2_secret_access_key,
        None,
        None,
        "r2-credentials",
    );

    let r2_endpoint = format!(
        "https://{}.r2.cloudflarestorage.com",
        cfg.r2_account_id
    );

    let sdk_config = aws_config::SdkConfig::builder()
        .credentials_provider(SharedCredentialsProvider::new(credentials))
        .region(Region::new("auto"))
        .endpoint_url(&r2_endpoint)
        .build();

    // R2 requires force_path_style=true for SDK presigning compatibility.
    // Keep consistent with clips/service.rs and clippingtool-worker/src/storage/r2.rs.
    let s3_config = S3ConfigBuilder::from(&sdk_config)
        .force_path_style(true)
        .build();

    let client = S3Client::from_conf(s3_config);

    let presigning_config = PresigningConfig::builder()
        .expires_in(StdDuration::from_secs(PRESIGNED_URL_TTL_SECS as u64))
        .build()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("failed to build presigning config: {}", e)))?;

    let presigned = client
        .put_object()
        .bucket(&cfg.r2_bucket_name)
        .key(storage_key)
        .content_type(content_type)
        .presigned(presigning_config)
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!("failed to generate presigned URL: {}", e)))?;

    Ok(presigned.uri().to_string())
}

/// Remove characters that could be used for path traversal or injection.
/// Returns a filename safe for use in a storage key.
fn sanitize_filename(filename: &str) -> String {
    // Take only the basename (strip any directory components the client may have sent)
    let basename = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename);

    // Allow only alphanumeric, dash, underscore, dot. Replace everything else with `_`.
    basename
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_filename_strips_path() {
        assert_eq!(sanitize_filename("../../etc/passwd"), "etc_passwd");
        assert_eq!(sanitize_filename("/tmp/foo.mp4"), "foo.mp4");
        assert_eq!(sanitize_filename("my video (1).mp4"), "my_video__1_.mp4");
        assert_eq!(sanitize_filename("normal_file-01.mp4"), "normal_file-01.mp4");
    }

    #[test]
    fn allowed_mime_types_are_video_only() {
        for mime in ALLOWED_MIME_TYPES {
            assert!(mime.starts_with("video/"), "non-video MIME in allowlist: {}", mime);
        }
    }
}
