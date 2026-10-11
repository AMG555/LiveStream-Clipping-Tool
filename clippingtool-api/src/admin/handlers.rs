//! Admin domain handlers — restricted exclusively to Platform Super Admins.
//!
//! Routes:
//!   GET   /v1/admin/stats                  — global platform metrics
//!   GET   /v1/admin/organizations          — list all tenant organizations
//!   POST  /v1/admin/organizations          — provision tenant + master account + quota
//!   PATCH /v1/admin/organizations/:id/quota  — update stream quota
//!   PATCH /v1/admin/organizations/:id/status — update tenant status (active/suspended)

use axum::{
    extract::{Path, State},
    routing::{delete, get, patch},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;
use validator::Validate;

use crate::{
    auth::middleware::AuthUser,
    errors::AppError,
    infrastructure::AppState,
    validation::validate,
};

/// Mount admin routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/stats",                         get(stats_handler))
        .route("/organizations",                 get(list_organizations_handler).post(provision_organization_handler))
        .route("/organizations/:id/quota",       patch(update_quota_handler))
        .route("/organizations/:id/status",      patch(update_status_handler))
        .route("/users",                         get(list_users_handler))
        .route("/users/invite",                  axum::routing::post(invite_user_handler))
        .route("/users/:id/status",              patch(update_user_status_handler))
        .route("/users/:id",                     delete(delete_user_handler))
}

/// Enforce that the authenticated caller is a Platform Super Admin.
/// Returns a 404 Not Found to prevent route probing by unauthorized callers.
fn require_admin(state: &AppState, user: &AuthUser) -> Result<(), AppError> {
    if !state.config.is_platform_admin(&user.email) {
        return Err(AppError::NotFound("Not found".into()));
    }
    Ok(())
}

// ── GET /v1/admin/stats ───────────────────────────────────────────────────────

async fn stats_handler(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<serde_json::Value>, AppError> {
    require_admin(&state, &user)?;

    let total_orgs: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) FROM organizations WHERE status != 'deleted'"#
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(0);

    let active_streams: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) FROM streams WHERE actual_state NOT IN ('stopped', 'failed') AND deleted_at IS NULL"#
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(0);

    let total_users: i64 = sqlx::query_scalar!(
        r#"SELECT COUNT(*) FROM users WHERE status = 'active'"#
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(0);

    let node_stats = sqlx::query!(
        r#"
        SELECT
            COUNT(*) as total_nodes,
            COALESCE(SUM(capacity_streams), 0) as total_capacity,
            COALESCE(SUM(active_streams), 0) as node_active_streams
        FROM media_nodes
        WHERE state IN ('active', 'provisioning')
        "#
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    let total_workers: i64 = sqlx::query_scalar(
        r#"
        SELECT COUNT(*)
        FROM worker_pool_members
        WHERE last_heartbeat_at > NOW() - INTERVAL '60 seconds'
        "#,
    )
    .fetch_one(&state.db)
    .await
    .unwrap_or(0);

    Ok(Json(json!({
        "total_organizations": total_orgs,
        "active_streams": active_streams,
        "total_users": total_users,
        "media_nodes": {
            "total_nodes": node_stats.total_nodes.unwrap_or(0),
            "total_capacity": node_stats.total_capacity.unwrap_or(0),
            "active_streams": node_stats.node_active_streams.unwrap_or(0),
        },
        "active_workers": total_workers,
    })))
}

// ── GET /v1/admin/organizations ───────────────────────────────────────────────

async fn list_organizations_handler(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<serde_json::Value>, AppError> {
    require_admin(&state, &user)?;

    let rows = sqlx::query!(
        r#"
        SELECT
            o.id,
            o.name,
            o.slug,
            o.plan_tier,
            o.status,
            o.created_at,
            oq.max_concurrent_streams,
            (
                SELECT COUNT(*)
                FROM streams s
                WHERE s.organization_id = o.id
                  AND s.deleted_at IS NULL
            ) AS active_stream_count,
            u.email AS owner_email,
            u.display_name AS owner_name
        FROM organizations o
        LEFT JOIN organization_quotas oq ON oq.organization_id = o.id
        LEFT JOIN memberships m ON m.organization_id = o.id AND m.role = 'owner'
        LEFT JOIN users u ON u.id = m.user_id
        WHERE o.status != 'deleted'
        ORDER BY o.created_at DESC
        "#
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.into_iter().map(|r| json!({
        "id": r.id,
        "name": r.name,
        "slug": r.slug,
        "plan_tier": r.plan_tier,
        "status": r.status,
        "created_at": r.created_at,
        "max_concurrent_streams": r.max_concurrent_streams,
        "active_stream_count": r.active_stream_count.unwrap_or(0),
        "owner_email": r.owner_email,
        "owner_name": r.owner_name,
    })).collect();

    Ok(Json(json!({ "data": data })))
}

// ── POST /v1/admin/organizations ──────────────────────────────────────────────

#[derive(Debug, Deserialize, Validate)]
struct ProvisionOrgInput {
    #[validate(length(min = 2, max = 128, message = "name must be 2-128 characters"))]
    #[validate(custom(function = "crate::validation::no_html"))]
    name: String,

    #[validate(length(min = 2, max = 64, message = "slug must be 2-64 characters"))]
    slug: String,

    #[validate(email(message = "valid owner email required"))]
    owner_email: String,

    #[validate(custom(function = "crate::validation::opt_no_html"))]
    owner_name: Option<String>,

    #[validate(range(min = 1, max = 50, message = "quota must be between 1 and 50 streams"))]
    max_concurrent_streams: Option<i32>,

    plan_tier: Option<String>,
}

async fn provision_organization_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ProvisionOrgInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_admin(&state, &user)?;
    validate(&body)?;

    let slug = body.slug.trim().to_lowercase();
    if !slug.chars().all(|c| c.is_alphanumeric() || c == '-') {
        return Err(AppError::Validation(
            "slug may only contain letters, numbers, and hyphens".into(),
        ));
    }

    let owner_email = body.owner_email.trim().to_lowercase();
    let stream_quota = body.max_concurrent_streams.unwrap_or(2);
    let plan = body.plan_tier.unwrap_or_else(|| "starter".to_string());

    let mut tx = state.db.begin().await.map_err(AppError::Database)?;

    // 1. Insert organization
    let org = sqlx::query!(
        r#"
        INSERT INTO organizations (name, slug, plan_tier)
        VALUES ($1, $2, $3)
        RETURNING id, name, slug, plan_tier, created_at
        "#,
        body.name.trim(),
        slug,
        plan,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if e.to_string().contains("unique") {
            AppError::Conflict("an organization with this slug already exists".into())
        } else {
            AppError::Database(e)
        }
    })?;

    // 2. Set stream quota in organization_quotas
    sqlx::query!(
        r#"
        INSERT INTO organization_quotas (organization_id, max_concurrent_streams)
        VALUES ($1, $2)
        ON CONFLICT (organization_id)
        DO UPDATE SET max_concurrent_streams = EXCLUDED.max_concurrent_streams, updated_at = NOW()
        "#,
        org.id,
        stream_quota,
    )
    .execute(&mut *tx)
    .await
    .map_err(AppError::Database)?;

    // 3. Find or insert owner user in users table
    let owner_user = sqlx::query!(
        r#"
        INSERT INTO users (email, display_name, status)
        VALUES ($1, $2, 'active')
        ON CONFLICT (email)
        DO UPDATE SET display_name = COALESCE(users.display_name, EXCLUDED.display_name)
        RETURNING id, email, display_name
        "#,
        owner_email,
        body.owner_name.as_deref().unwrap_or("Client Admin"),
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(AppError::Database)?;

    // 4. Create owner membership
    sqlx::query!(
        r#"
        INSERT INTO memberships (user_id, organization_id, role)
        VALUES ($1, $2, 'owner')
        ON CONFLICT (organization_id, user_id)
        DO UPDATE SET role = 'owner'
        "#,
        owner_user.id,
        org.id,
    )
    .execute(&mut *tx)
    .await
    .map_err(AppError::Database)?;

    tx.commit().await.map_err(AppError::Database)?;

    tracing::info!(
        admin_email = %user.email,
        org_id = %org.id,
        org_slug = %org.slug,
        owner_email = %owner_email,
        max_streams = stream_quota,
        "tenant organization provisioned by platform admin"
    );

    Ok(Json(json!({
        "id": org.id,
        "name": org.name,
        "slug": org.slug,
        "plan_tier": org.plan_tier,
        "max_concurrent_streams": stream_quota,
        "owner_email": owner_user.email,
        "owner_name": owner_user.display_name,
        "created_at": org.created_at,
    })))
}

// ── PATCH /v1/admin/organizations/:id/quota ───────────────────────────────────

#[derive(Debug, Deserialize, Validate)]
struct UpdateQuotaInput {
    #[validate(range(min = 1, max = 100, message = "max_concurrent_streams must be between 1 and 100"))]
    max_concurrent_streams: i32,
}

async fn update_quota_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(org_id): Path<Uuid>,
    Json(body): Json<UpdateQuotaInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_admin(&state, &user)?;
    validate(&body)?;

    sqlx::query!(
        r#"
        INSERT INTO organization_quotas (organization_id, max_concurrent_streams)
        VALUES ($1, $2)
        ON CONFLICT (organization_id)
        DO UPDATE SET max_concurrent_streams = EXCLUDED.max_concurrent_streams, updated_at = NOW()
        "#,
        org_id,
        body.max_concurrent_streams,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    tracing::info!(
        admin_email = %user.email,
        org_id = %org_id,
        max_streams = body.max_concurrent_streams,
        "organization stream quota updated by platform admin"
    );

    Ok(Json(json!({
        "organization_id": org_id,
        "max_concurrent_streams": body.max_concurrent_streams,
    })))
}

// ── PATCH /v1/admin/organizations/:id/status ──────────────────────────────────

#[derive(Debug, Deserialize)]
struct UpdateStatusInput {
    status: String,
}

async fn update_status_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(org_id): Path<Uuid>,
    Json(body): Json<UpdateStatusInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_admin(&state, &user)?;

    let status = body.status.trim().to_lowercase();
    if status != "active" && status != "suspended" {
        return Err(AppError::Validation("status must be 'active' or 'suspended'".into()));
    }

    let rows_affected = sqlx::query!(
        r#"
        UPDATE organizations
        SET status = $1, updated_at = NOW()
        WHERE id = $2
        "#,
        status,
        org_id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?
    .rows_affected();

    if rows_affected == 0 {
        return Err(AppError::NotFound("organization not found".into()));
    }

    tracing::info!(
        admin_email = %user.email,
        org_id = %org_id,
        status = %status,
        "organization status updated by platform admin"
    );

    Ok(Json(json!({
        "organization_id": org_id,
        "status": status,
    })))
}

// ── GET /v1/admin/users ───────────────────────────────────────────────────────
/// List every platform user with their org memberships.

async fn list_users_handler(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<serde_json::Value>, AppError> {
    require_admin(&state, &user)?;

    let rows = sqlx::query!(
        r#"
        SELECT
            u.id,
            u.email,
            u.display_name,
            u.status,
            u.created_at,
            u.auth_user_id,
            COALESCE(
                json_agg(
                    json_build_object(
                        'org_id',   m.organization_id,
                        'org_name', o.name,
                        'org_slug', o.slug,
                        'role',     m.role
                    )
                ) FILTER (WHERE m.organization_id IS NOT NULL),
                '[]'
            ) AS memberships
        FROM users u
        LEFT JOIN memberships m ON m.user_id = u.id
        LEFT JOIN organizations o ON o.id = m.organization_id
        GROUP BY u.id
        ORDER BY u.created_at DESC
        "#
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.into_iter().map(|r| json!({
        "id":           r.id,
        "email":        r.email,
        "display_name": r.display_name,
        "status":       r.status,
        "auth_user_id": r.auth_user_id,
        "created_at":   r.created_at,
        "memberships":  r.memberships,
    })).collect();

    Ok(Json(json!({ "data": data })))
}

// ── POST /v1/admin/users/invite ───────────────────────────────────────────────
/// Pre-provision a user by email and grant them a role in an existing org.
/// The user logs in for the first time → auth middleware links their auth_user_id.

#[derive(Debug, Deserialize, Validate)]
struct InviteUserInput {
    #[validate(email(message = "valid email required"))]
    email: String,

    #[validate(custom(function = "crate::validation::opt_no_html"))]
    display_name: Option<String>,

    /// UUID of the organization to add this user to.
    organization_id: Uuid,

    /// Role within that org: "viewer" | "editor" | "administrator" | "owner"
    #[validate(custom(function = "crate::validation::valid_org_role"))]
    role: String,
}

async fn invite_user_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<InviteUserInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_admin(&state, &user)?;
    validate(&body)?;

    let email = body.email.trim().to_lowercase();

    let mut tx = state.db.begin().await.map_err(AppError::Database)?;

    // Upsert user row (pre-provision without auth_user_id — linked on first login)
    let invited_user = sqlx::query!(
        r#"
        INSERT INTO users (email, display_name, status)
        VALUES ($1, $2, 'active')
        ON CONFLICT (email)
        DO UPDATE SET
            display_name = COALESCE(users.display_name, EXCLUDED.display_name),
            status       = 'active'
        RETURNING id, email, display_name, status
        "#,
        email,
        body.display_name.as_deref().unwrap_or(""),
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(AppError::Database)?;

    // Verify org exists
    let org_exists: bool = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM organizations WHERE id = $1 AND status != 'deleted')",
        body.organization_id,
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(false);

    if !org_exists {
        return Err(AppError::NotFound("organization not found".into()));
    }

    // Upsert membership
    sqlx::query!(
        r#"
        INSERT INTO memberships (user_id, organization_id, role, invited_by)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT (user_id, organization_id)
        DO UPDATE SET role = EXCLUDED.role
        "#,
        invited_user.id,
        body.organization_id,
        body.role,
        user.id,
    )
    .execute(&mut *tx)
    .await
    .map_err(AppError::Database)?;

    tx.commit().await.map_err(AppError::Database)?;

    tracing::info!(
        admin_email   = %user.email,
        invited_email = %email,
        org_id        = %body.organization_id,
        role          = %body.role,
        "user invited by platform admin"
    );

    Ok(Json(json!({
        "id":           invited_user.id,
        "email":        invited_user.email,
        "display_name": invited_user.display_name,
        "status":       invited_user.status,
        "organization_id": body.organization_id,
        "role":         body.role,
    })))
}

// ── PATCH /v1/admin/users/:id/status ─────────────────────────────────────────
/// Activate or deactivate a user platform-wide.

#[derive(Debug, Deserialize)]
struct UpdateUserStatusInput {
    /// "active" | "deactivated"
    status: String,
}

async fn update_user_status_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(target_id): Path<Uuid>,
    Json(body): Json<UpdateUserStatusInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    require_admin(&state, &user)?;

    let status = body.status.trim().to_lowercase();
    if status != "active" && status != "deactivated" {
        return Err(AppError::Validation("status must be 'active' or 'deactivated'".into()));
    }

    // Prevent self-deactivation
    if target_id == user.id && status == "deactivated" {
        return Err(AppError::Validation("cannot deactivate your own account".into()));
    }

    let rows = sqlx::query!(
        "UPDATE users SET status = $1, updated_at = NOW() WHERE id = $2",
        status,
        target_id,
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?
    .rows_affected();

    if rows == 0 {
        return Err(AppError::NotFound("user not found".into()));
    }

    tracing::info!(
        admin_email = %user.email,
        target_id   = %target_id,
        status      = %status,
        "user status updated by platform admin"
    );

    Ok(Json(json!({
        "id":     target_id,
        "status": status,
    })))
}

// ── DELETE /v1/admin/users/:id ────────────────────────────────────────────────
/// Hard-delete a user from the platform.
///
/// Removes:
///   1. All memberships for the user.
///   2. The user row itself (hard delete — no soft-delete column on `users`).
///
/// Safety guards:
///   - Cannot delete your own account.
///   - Cannot delete a user who is the sole owner of any organization
///     (their org would be left ownerless — suspend the org first).
///
/// Returns 204 No Content on success.

async fn delete_user_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(target_id): Path<Uuid>,
) -> Result<axum::http::StatusCode, AppError> {
    require_admin(&state, &user)?;

    // Prevent self-deletion
    if target_id == user.id {
        return Err(AppError::Validation("cannot delete your own account".into()));
    }

    // Guard: if this user is the sole owner of any active organization, block deletion.
    // The admin must either reassign ownership or suspend/delete the org first.
    let sole_owned_orgs: i64 = sqlx::query_scalar!(
        r#"
        SELECT COUNT(DISTINCT m.organization_id)
        FROM memberships m
        WHERE m.user_id = $1
          AND m.role    = 'owner'
          AND (
              SELECT COUNT(*)
              FROM memberships m2
              WHERE m2.organization_id = m.organization_id
                AND m2.role            = 'owner'
          ) = 1
        "#,
        target_id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(0);

    if sole_owned_orgs > 0 {
        return Err(AppError::Validation(
            "cannot delete user: they are the sole owner of one or more organizations. \
             Reassign or suspend those organizations first.".into(),
        ));
    }

    let mut tx = state.db.begin().await.map_err(AppError::Database)?;

    // 1. Remove all memberships
    sqlx::query!(
        "DELETE FROM memberships WHERE user_id = $1",
        target_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(AppError::Database)?;

    // 2. Delete the user row
    let rows = sqlx::query!(
        "DELETE FROM users WHERE id = $1",
        target_id,
    )
    .execute(&mut *tx)
    .await
    .map_err(AppError::Database)?
    .rows_affected();

    if rows == 0 {
        return Err(AppError::NotFound("user not found".into()));
    }

    tx.commit().await.map_err(AppError::Database)?;

    tracing::info!(
        admin_email = %user.email,
        target_id   = %target_id,
        "user deleted by platform admin"
    );

    Ok(axum::http::StatusCode::NO_CONTENT)
}
