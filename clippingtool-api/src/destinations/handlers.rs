//! HTTP handlers for the destinations domain.
//!
//! Routes:
//!   GET    /v1/destinations              — list destinations for org
//!   POST   /v1/destinations              — create destination
//!   GET    /v1/destinations/:id          — get single destination
//!   PATCH  /v1/destinations/:id          — update name/platform
//!   DELETE /v1/destinations/:id          — soft-delete destination
//!
//! SECURITY: RTMP URLs and platform stream keys are encrypted at rest using
//! AES-256-GCM before being written to PostgreSQL.
//!
//! Encryption key: `CREDENTIAL_ENCRYPTION_KEY` env var (32 bytes, base64).
//! Generated with: `openssl rand -base64 32`
//!
//! The encrypted values are NEVER returned to clients — only metadata is
//! returned. Credentials are used server-side when MediaMTX forwards to
//! the destination platform.

use axum::{
    extract::{Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;
use uuid::Uuid;

use crate::{
    auth::{
        middleware::AuthUser,
        rbac::{require_role, OrgRole},
    },
    crypto::{encrypt_credential, decrypt_credential},
    errors::AppError,
    infrastructure::AppState,
    validation::{validate, CreateDestinationInput},
};

/// Mount destinations routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/",    get(list_handler).post(create_handler))
        .route("/:id", get(get_handler).patch(update_handler).delete(delete_handler))
        // Credential rotation: POST /v1/destinations/:id/credentials
        .route("/:id/credentials", post(rotate_credentials_handler))
}

// ── Query params ──────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct ListQuery {
    organization_id: Uuid,
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
}

fn default_limit() -> i64 { 50 }

// ── GET /v1/destinations?organization_id=… ───────────────────────────────────

async fn list_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(q): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    let is_member = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM memberships WHERE user_id=$1 AND organization_id=$2)",
        user.id, q.organization_id
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(false);

    if !is_member {
        return Err(AppError::Forbidden);
    }

    let rows = sqlx::query!(
        r#"
        SELECT id, name, platform, status, created_at, updated_at
        FROM   destinations
        WHERE  organization_id = $1
          AND  deleted_at IS NULL
        ORDER  BY created_at DESC
        LIMIT  $2 OFFSET $3
        "#,
        q.organization_id,
        q.limit,
        q.offset,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    // NOTE: credentials (rtmp_url, stream_key) are NEVER returned — metadata only.
    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":         r.id,
        "name":       r.name,
        "platform":   r.platform,
        "status":     r.status,
        "created_at": r.created_at,
        "updated_at": r.updated_at,
    })).collect();

    Ok(Json(json!({ "data": data, "limit": q.limit, "offset": q.offset })))
}

// ── POST /v1/destinations ─────────────────────────────────────────────────────

#[derive(Deserialize)]
struct CreateDestinationBody {
    organization_id: Uuid,
    #[serde(flatten)]
    input: CreateDestinationInput,
    /// RTMP ingest URL for the platform (e.g. `rtmps://live.youtube.com/live2/`).
    /// Encrypted at rest with AES-256-GCM before storage. NEVER returned to clients.
    rtmp_url: Option<String>,
    /// Platform stream key (secret). Encrypted at rest. NEVER returned to clients.
    stream_key_secret: Option<String>,
}

async fn create_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CreateDestinationBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    validate(&body.input)?;

    // Only administrator or owner may add destinations
    require_role(&state.db, user.id, body.organization_id, OrgRole::Administrator).await?;

    let key = &state.config.credential_encryption_key;

    // Encrypt both credentials before storage.
    // If the caller omits them, store NULL (credentials can be added later via
    // the rotate_credentials_handler).
    let encrypted_rtmp_url = body.rtmp_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|v| encrypt_credential(key, v))
        .transpose()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("credential encrypt: {}", e)))?;

    let encrypted_stream_key = body.stream_key_secret
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|v| encrypt_credential(key, v))
        .transpose()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("credential encrypt: {}", e)))?;

    let row = sqlx::query(
        r#"
        INSERT INTO destinations (
            organization_id, name, platform, rtmp_url, stream_key_encrypted,
            status, created_by
        )
        VALUES ($1, $2, $3, $4, $5, 'inactive', $6)
        RETURNING id, name, platform, status, created_at, updated_at
        "#
    )
    .bind(body.organization_id)
    .bind(&body.input.name)
    .bind(&body.input.platform)
    .bind(encrypted_rtmp_url.as_deref())
    .bind(encrypted_stream_key.as_deref())
    .bind(user.id)
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    let dest_id: Uuid = row.try_get("id").map_err(AppError::Database)?;
    let dest_name: String = row.try_get("name").map_err(AppError::Database)?;
    let dest_platform: String = row.try_get("platform").map_err(AppError::Database)?;
    let dest_status: String = row.try_get("status").map_err(AppError::Database)?;
    let dest_created_at: chrono::DateTime<chrono::Utc> = row.try_get("created_at").map_err(AppError::Database)?;
    let dest_updated_at: chrono::DateTime<chrono::Utc> = row.try_get("updated_at").map_err(AppError::Database)?;

    tracing::info!(
        user_id  = %user.id,
        org_id   = %body.organization_id,
        dest_id  = %dest_id,
        platform = %dest_platform,
        has_rtmp_url    = encrypted_rtmp_url.is_some(),
        has_stream_key  = encrypted_stream_key.is_some(),
        "destination created (credentials encrypted at rest)"
    );

    // Never echo credentials back — metadata only.
    Ok(Json(json!({
        "id":         dest_id,
        "name":       dest_name,
        "platform":   dest_platform,
        "status":     dest_status,
        "created_at": dest_created_at,
        "updated_at": dest_updated_at,
    })))
}

// ── GET /v1/destinations/:id ──────────────────────────────────────────────────

async fn get_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT d.id, d.name, d.platform, d.status, d.organization_id,
               d.created_at, d.updated_at
        FROM   destinations d
        JOIN   memberships m ON m.organization_id = d.organization_id
        WHERE  d.id = $1
          AND  m.user_id = $2
          AND  d.deleted_at IS NULL
        "#,
        id,
        user.id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("destination not found".into()))?;

    // Credentials NEVER returned — metadata only.
    Ok(Json(json!({
        "id":              row.id,
        "name":            row.name,
        "platform":        row.platform,
        "status":          row.status,
        "organization_id": row.organization_id,
        "created_at":      row.created_at,
        "updated_at":      row.updated_at,
    })))
}

// ── PATCH /v1/destinations/:id ────────────────────────────────────────────────

#[derive(Deserialize, validator::Validate)]
struct UpdateDestinationBody {
    #[validate(length(min = 1, max = 128, message = "name must be 1-128 characters"))]
    #[validate(custom(function = "crate::validation::opt_no_html"))]
    name: Option<String>,
}

async fn update_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateDestinationBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    crate::validation::validate(&body)?;

    let row = sqlx::query(
        r#"
        UPDATE destinations d
        SET    name       = COALESCE($3, d.name),
               updated_at = NOW()
        FROM   memberships m
        WHERE  d.id              = $1
          AND  m.organization_id = d.organization_id
          AND  m.user_id         = $2
          AND  d.deleted_at IS NULL
        RETURNING d.id, d.name, d.platform, d.status, d.created_at, d.updated_at
        "#
    )
    .bind(id)
    .bind(user.id)
    .bind(body.name.as_deref())
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("destination not found".into()))?;

    let dest_id: Uuid = row.try_get("id").map_err(AppError::Database)?;
    let dest_name: String = row.try_get("name").map_err(AppError::Database)?;
    let dest_platform: String = row.try_get("platform").map_err(AppError::Database)?;
    let dest_status: String = row.try_get("status").map_err(AppError::Database)?;
    let dest_created_at: chrono::DateTime<chrono::Utc> = row.try_get("created_at").map_err(AppError::Database)?;
    let dest_updated_at: chrono::DateTime<chrono::Utc> = row.try_get("updated_at").map_err(AppError::Database)?;

    Ok(Json(json!({
        "id":         dest_id,
        "name":       dest_name,
        "platform":   dest_platform,
        "status":     dest_status,
        "created_at": dest_created_at,
        "updated_at": dest_updated_at,
    })))
}

// ── DELETE /v1/destinations/:id ───────────────────────────────────────────────

async fn delete_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Only administrator/owner may delete destinations
    let org_id: Option<Uuid> = sqlx::query_scalar!(
        "SELECT organization_id FROM destinations WHERE id = $1 AND deleted_at IS NULL",
        id
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    let org_id = org_id.ok_or_else(|| AppError::NotFound("destination not found".into()))?;
    require_role(&state.db, user.id, org_id, OrgRole::Administrator).await?;

    let affected = sqlx::query!(
        "UPDATE destinations SET deleted_at = NOW(), updated_at = NOW()
         WHERE id = $1 AND deleted_at IS NULL",
        id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        return Err(AppError::NotFound("destination not found".into()));
    }

    tracing::info!(user_id = %user.id, dest_id = %id, "destination deleted");

    Ok(Json(json!({ "deleted": true })))
}

// ── POST /v1/destinations/:id/credentials ────────────────────────────────────
// Rotate RTMP URL and/or stream key without returning any values.

#[derive(Deserialize)]
struct RotateCredentialsBody {
    /// New RTMP ingest URL. If omitted, existing RTMP URL is retained.
    rtmp_url: Option<String>,
    /// New platform stream key. If omitted, existing stream key is retained.
    stream_key_secret: Option<String>,
}

/// POST /v1/destinations/:id/credentials
///
/// Allows an administrator to set or rotate the destination credentials.
/// Credentials are encrypted with AES-256-GCM before being stored.
/// Existing values are overwritten only for the fields provided.
async fn rotate_credentials_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<RotateCredentialsBody>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Verify the destination belongs to an org where user is admin
    let org_id: Option<Uuid> = sqlx::query_scalar!(
        "SELECT organization_id FROM destinations WHERE id = $1 AND deleted_at IS NULL",
        id
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    let org_id = org_id.ok_or_else(|| AppError::NotFound("destination not found".into()))?;
    require_role(&state.db, user.id, org_id, OrgRole::Administrator).await?;

    let key = &state.config.credential_encryption_key;

    let encrypted_rtmp_url = body.rtmp_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|v| encrypt_credential(key, v))
        .transpose()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("credential encrypt: {}", e)))?;

    let encrypted_stream_key = body.stream_key_secret
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|v| encrypt_credential(key, v))
        .transpose()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("credential encrypt: {}", e)))?;

    // Only overwrite fields that were explicitly provided.
    sqlx::query!(
        r#"
        UPDATE destinations
        SET    rtmp_url            = COALESCE($2, rtmp_url),
               stream_key_encrypted = COALESCE($3, stream_key_encrypted),
               updated_at          = NOW()
        WHERE  id = $1
          AND  deleted_at IS NULL
        "#,
        id,
        encrypted_rtmp_url,
        encrypted_stream_key,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    tracing::info!(
        user_id  = %user.id,
        dest_id  = %id,
        rotated_rtmp = encrypted_rtmp_url.is_some(),
        rotated_key  = encrypted_stream_key.is_some(),
        "destination credentials rotated"
    );

    Ok(Json(json!({ "rotated": true })))
}

/// Decrypt a stored destination credential for internal server-side use.
///
/// ONLY used by the publishing job executor that needs the actual RTMP URL/key
/// to configure MediaMTX forward destinations. NEVER called from HTTP handlers.
#[allow(dead_code)]
pub fn decrypt_destination_credential(
    key: &[u8; 32],
    encrypted: &str,
) -> Result<String, AppError> {
    decrypt_credential(key, encrypted)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("credential decrypt: {}", e)))
}
