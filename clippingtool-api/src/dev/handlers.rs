//! Bootstrap endpoint for local testing without Supabase Auth.
//! Creates test organization, user, and stream with RTMP key.

use axum::{extract::State, Json};
use serde::Serialize;
use tracing::{info, warn};
use uuid::Uuid;

use crate::errors::AppError;
use crate::infrastructure::AppState;

#[derive(Serialize)]
pub struct BootstrapResponse {
    pub message: String,
    pub organization_id: Uuid,
    pub organization_name: String,
    pub user_id: Uuid,
    pub stream_id: Uuid,
    pub stream_name: String,
    pub rtmp_url: String,
    pub rtmp_key: String,
    pub hls_url: String,
    pub srt_url: String,
}

/// POST /v1/dev/bootstrap-local-test
///
/// Creates a complete test setup:
/// - Organization "Local Test Org"
/// - User "test@local.dev"
/// - Stream "Test Stream" with generated RTMP key
///
/// Only available in development mode (AUTH_DEV_BYPASS=true).
pub async fn bootstrap_local_test(
    State(state): State<AppState>,
) -> Result<Json<BootstrapResponse>, AppError> {
    if !state.config.clerk_dev_bypass {
        return Err(AppError::Forbidden);
    }

    warn!("Bootstrap endpoint called — creating test data for local development");

    let pool = state.superuser_db.pool();
    let mut tx = pool.begin().await?;

    // Check if test org already exists
    let existing: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM organizations WHERE name = 'Local Test Org' LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;

    if let Some((org_id,)) = existing {
        info!(%org_id, "test organization already exists — checking existing stream");

        let stream: Option<(Uuid, String, String)> = sqlx::query_as(
            "SELECT id, name, stream_key FROM streams WHERE organization_id = $1 LIMIT 1",
        )
        .bind(org_id)
        .fetch_optional(&mut *tx)
        .await?;

        let user: Option<(Uuid,)> = sqlx::query_as(
            "SELECT id FROM users WHERE email = 'test@local.dev' LIMIT 1",
        )
        .fetch_optional(&mut *tx)
        .await?;

        if let (Some((stream_id, stream_name, stream_key)), Some((user_id,))) = (stream, user) {
            let _ = sqlx::query(
                "UPDATE streams SET active_media_node_id = (SELECT id FROM media_nodes WHERE state = 'active' ORDER BY created_at ASC LIMIT 1) WHERE id = $1 AND active_media_node_id IS NULL"
            )
            .bind(stream_id)
            .execute(&mut *tx)
            .await;

            tx.commit().await?;

            return Ok(Json(BootstrapResponse {
                message: "Test environment already exists".to_string(),
                organization_id: org_id,
                organization_name: "Local Test Org".to_string(),
                user_id,
                stream_id,
                stream_name,
                rtmp_url: "rtmp://localhost:1935/live".to_string(),
                rtmp_key: stream_key.clone(),
                hls_url: format!("http://localhost:8888/live/{}/index.m3u8", stream_key),
                srt_url: format!("srt://localhost:8890?streamid=live/{}", stream_key),
            }));
        }
    }

    // 1. Create or get organization
    let org_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO organizations (name, slug, plan_tier, status, created_at, updated_at)
        VALUES ('Local Test Org', 'local-test', 'enterprise', 'active', NOW(), NOW())
        ON CONFLICT (slug) DO UPDATE SET updated_at = NOW()
        RETURNING id
        "#,
    )
    .fetch_one(&mut *tx)
    .await?;

    info!(%org_id, "test organization ready");

    // 2. Organization quota
    sqlx::query(
        r#"
        INSERT INTO organization_quotas (organization_id, max_concurrent_streams, updated_at)
        VALUES ($1, 10, NOW())
        ON CONFLICT (organization_id) DO NOTHING
        "#,
    )
    .bind(org_id)
    .execute(&mut *tx)
    .await?;

    // 3. Create or get user
    let user_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO users (
            auth_user_id, email, display_name, status,
            created_at, updated_at
        )
        VALUES (
            'dev-user-1',
            'test@local.dev',
            'Test User',
            'active',
            NOW(),
            NOW()
        )
        ON CONFLICT (email) DO UPDATE SET updated_at = NOW()
        RETURNING id
        "#,
    )
    .fetch_one(&mut *tx)
    .await?;

    info!(%user_id, "test user ready");

    // 4. Create membership
    sqlx::query(
        r#"
        INSERT INTO memberships (organization_id, user_id, role, created_at)
        VALUES ($1, $2, 'owner', NOW())
        ON CONFLICT (organization_id, user_id) DO NOTHING
        "#,
    )
    .bind(org_id)
    .bind(user_id)
    .execute(&mut *tx)
    .await?;

    // 5. Generate stream key (compact uuid)
    let stream_key = format!("test-stream-{}", &Uuid::new_v4().to_string()[..8]);

    // 6. Create stream — include ingest_url and playback_url so the dashboard
    //    can extract the stream key and the player can build the correct HLS URL.
    let ingest_url = format!("rtmp://localhost:1935/live/{}", stream_key);
    let playback_url = format!("http://localhost:8888/live/{}/index.m3u8", stream_key);

    let node_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM media_nodes WHERE state = 'active' ORDER BY created_at ASC LIMIT 1",
    )
    .fetch_optional(&mut *tx)
    .await?;

    let stream_id: Uuid = sqlx::query_scalar(
        r#"
        INSERT INTO streams (
            organization_id,
            created_by,
            name,
            stream_key,
            status,
            desired_state,
            actual_state,
            active_media_node_id,
            ingest_url,
            playback_url,
            enable_recording,
            created_at,
            updated_at
        )
        VALUES (
            $1,
            $2,
            'Test Stream',
            $3,
            'live',
            'live',
            'live',
            $4,
            $5,
            $6,
            true,
            NOW(),
            NOW()
        )
        RETURNING id
        "#,
    )
    .bind(org_id)
    .bind(user_id)
    .bind(&stream_key)
    .bind(node_id)
    .bind(&ingest_url)
    .bind(&playback_url)
    .fetch_one(&mut *tx)
    .await?;

    info!(%stream_id, stream_key = %stream_key, "test stream created");

    tx.commit().await?;

    Ok(Json(BootstrapResponse {
        message: "Test environment created successfully".to_string(),
        organization_id: org_id,
        organization_name: "Local Test Org".to_string(),
        user_id,
        stream_id,
        stream_name: "Test Stream".to_string(),
        rtmp_url: "rtmp://localhost:1935/live".to_string(),
        rtmp_key: stream_key.clone(),
        hls_url: format!("http://localhost:8888/live/{}/index.m3u8", stream_key),
        srt_url: format!("srt://localhost:8890?streamid=live/{}", stream_key),
    }))
}

/// GET /v1/dev/mock-storage/*key
///
/// Serves output files stored by worker in /tmp/clippingtool/r2 in local dev mode.
pub async fn serve_mock_storage(
    axum::extract::Path(key): axum::extract::Path<String>,
) -> Result<impl axum::response::IntoResponse, AppError> {
    let base = std::path::Path::new("/tmp/clippingtool/r2");
    let clean_key = key.trim_start_matches('/');
    let joined = base.join(clean_key);
    // Canonicalize to resolve any `../` components; reject if the resolved path
    // escapes the base directory (path traversal guard).
    let path = match joined.canonicalize() {
        Ok(p) => p,
        Err(_) => return Err(AppError::NotFound("File not found in local mock storage".into())),
    };
    if !path.starts_with(base) {
        return Err(AppError::NotFound("File not found in local mock storage".into()));
    }
    if path.exists() {
        if let Ok(bytes) = tokio::fs::read(&path).await {
            let mime = if key.ends_with(".mp4") {
                "video/mp4"
            } else if key.ends_with(".jpg") || key.ends_with(".jpeg") {
                "image/jpeg"
            } else {
                "application/octet-stream"
            };
            return Ok((
                [(axum::http::header::CONTENT_TYPE, mime)],
                bytes,
            ));
        }
    }
    Err(AppError::NotFound("File not found in local mock storage".into()))
}

