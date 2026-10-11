//! HTTP handlers for the organizations domain.
//!
//! Routes:
//!   GET    /v1/organizations              — list orgs for the authenticated user
//!   POST   /v1/organizations              — create a new organization
//!   GET    /v1/organizations/:id          — get org details
//!   PATCH  /v1/organizations/:id          — update org name (owner/admin only)
//!   GET    /v1/organizations/:id/members  — list members

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;
use validator::Validate;

use crate::{
    auth::{
        middleware::AuthUser,
        rbac::{require_role, OrgRole},
    },
    errors::AppError,
    infrastructure::AppState,
    validation::validate,
};

/// Mount organizations routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/",                            get(list_handler).post(create_handler))
        .route("/:id",                         get(get_handler).patch(update_handler))
        .route("/:id/quota",                   get(quota_handler))
        .route("/:id/members",                 get(list_members_handler).post(invite_member_handler))
        .route("/:id/members/:user_id",        delete(remove_member_handler).patch(change_role_handler))
}

// ── Input structs ─────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, Validate)]
struct CreateOrgInput {
    #[validate(length(min = 2, max = 128, message = "name must be 2-128 characters"))]
    #[validate(custom(function = "crate::validation::no_html"))]
    name: String,
    #[validate(length(min = 2, max = 64, message = "slug must be 2-64 characters"))]
    slug: String,
}

#[derive(Debug, Deserialize, Validate)]
struct UpdateOrgInput {
    #[validate(length(min = 2, max = 128, message = "name must be 2-128 characters"))]
    #[validate(custom(function = "crate::validation::opt_no_html"))]
    name: Option<String>,
}

// ── GET /v1/organizations ─────────────────────────────────────────────────────

async fn list_handler(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<serde_json::Value>, AppError> {
    let rows = sqlx::query!(
        r#"
        SELECT o.id, o.name, o.slug, o.plan_tier, o.created_at,
               m.role
        FROM   organizations o
        JOIN   memberships m ON m.organization_id = o.id
        WHERE  m.user_id = $1
        ORDER  BY o.created_at ASC
        "#,
        user.id,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.iter().map(|r| json!({
        "id":         r.id,
        "name":       r.name,
        "slug":       r.slug,
        "plan_tier":  r.plan_tier,
        "role":       r.role,
        "created_at": r.created_at,
    })).collect();

    Ok(Json(json!({ "data": data })))
}

// ── POST /v1/organizations ────────────────────────────────────────────────────

async fn create_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CreateOrgInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    if !state.config.is_platform_admin(&user.email) {
        return Err(AppError::Forbidden);
    }

    validate(&body)?;

    // slug: alphanumeric + hyphens only
    if !body.slug.chars().all(|c| c.is_alphanumeric() || c == '-') {
        return Err(AppError::Validation(
            "slug may only contain letters, numbers, and hyphens".into(),
        ));
    }

    let mut tx = state.db.begin().await.map_err(AppError::Database)?;

    // Create org
    let org = sqlx::query!(
        r#"
        INSERT INTO organizations (name, slug, plan_tier)
        VALUES ($1, $2, 'free')
        RETURNING id, name, slug, plan_tier, created_at
        "#,
        body.name,
        body.slug.to_lowercase(),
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

    // Add creator as owner
    sqlx::query!(
        r#"
        INSERT INTO memberships (user_id, organization_id, role)
        VALUES ($1, $2, 'owner')
        "#,
        user.id,
        org.id,
    )
    .execute(&mut *tx)
    .await
    .map_err(AppError::Database)?;

    tx.commit().await.map_err(AppError::Database)?;

    tracing::info!(
        user_id = %user.id,
        org_id  = %org.id,
        slug    = %org.slug,
        "organization created"
    );

    Ok(Json(json!({
        "id":         org.id,
        "name":       org.name,
        "slug":       org.slug,
        "plan_tier":  org.plan_tier,
        "role":       "owner",
        "created_at": org.created_at,
    })))
}

// ── GET /v1/organizations/:id ─────────────────────────────────────────────────

async fn get_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    let row = sqlx::query!(
        r#"
        SELECT o.id, o.name, o.slug, o.plan_tier, o.created_at, o.updated_at,
               m.role
        FROM   organizations o
        JOIN   memberships m ON m.organization_id = o.id
        WHERE  o.id = $1
          AND  m.user_id = $2
        "#,
        id,
        user.id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?
    .ok_or_else(|| AppError::NotFound("organization not found".into()))?;

    Ok(Json(json!({
        "id":         row.id,
        "name":       row.name,
        "slug":       row.slug,
        "plan_tier":  row.plan_tier,
        "role":       row.role,
        "created_at": row.created_at,
        "updated_at": row.updated_at,
    })))
}

// ── PATCH /v1/organizations/:id ───────────────────────────────────────────────

async fn update_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(body): Json<UpdateOrgInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    validate(&body)?;

    // Only owner or admin may update org settings
    let role: Option<String> = sqlx::query_scalar!(
        "SELECT role FROM memberships WHERE user_id=$1 AND organization_id=$2",
        user.id, id
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    match role.as_deref() {
        Some("owner") | Some("administrator") => {}
        Some(_) => return Err(AppError::Forbidden),
        None    => return Err(AppError::NotFound("organization not found".into())),
    }

    let row = sqlx::query!(
        r#"
        UPDATE organizations
        SET    name       = COALESCE($2, name),
               updated_at = NOW()
        WHERE  id = $1
        RETURNING id, name, slug, plan_tier, updated_at
        "#,
        id,
        body.name.as_deref(),
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?;

    Ok(Json(json!({
        "id":         row.id,
        "name":       row.name,
        "slug":       row.slug,
        "plan_tier":  row.plan_tier,
        "updated_at": row.updated_at,
    })))
}

// ── GET /v1/organizations/:id/members ─────────────────────────────────────────

async fn list_members_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Must be a member to list members
    let is_member = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM memberships WHERE user_id=$1 AND organization_id=$2)",
        user.id, id
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(false);

    if !is_member {
        return Err(AppError::NotFound("organization not found".into()));
    }

    let rows = sqlx::query!(
        r#"
        SELECT u.id, u.display_name, u.email, m.role, m.created_at
        FROM   memberships m
        JOIN   users u ON u.id = m.user_id
        WHERE  m.organization_id = $1
          AND  u.status != 'deactivated'
        ORDER  BY m.created_at ASC
        "#,
        id,
    )
    .fetch_all(&state.db)
    .await
    .map_err(AppError::Database)?;

    let data: Vec<_> = rows.iter().map(|r| json!({
        "user_id":      r.id,
        "display_name": r.display_name,
        "email":        r.email,
        "role":         r.role,
        "joined_at":    r.created_at,
    })).collect();

    Ok(Json(json!({ "data": data })))
}

// ── POST /v1/organizations/:id/members ────────────────────────────────────────
/// Invite a user to the organization by email.
/// Requires: Administrator or Owner.
/// Anti-escalation: cannot grant a role higher than your own.

#[derive(Debug, Deserialize, Validate)]
struct InviteMemberInput {
    #[validate(email(message = "must be a valid email address"))]
    email: String,
    #[validate(custom(function = "crate::validation::valid_org_role"))]
    role: String,
}

async fn invite_member_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(org_id): Path<Uuid>,
    Json(body): Json<InviteMemberInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    body.validate().map_err(|e| AppError::Validation(e.to_string()))?;

    // Require administrator or owner to invite
    let inviter_role = require_role(&state.db, user.id, org_id, OrgRole::Administrator).await?;

    // Anti-escalation: cannot grant a higher role than your own
    let invited_role = OrgRole::from_str(&body.role)
        .ok_or_else(|| AppError::Validation("invalid role".into()))?;

    if invited_role > inviter_role {
        return Err(AppError::Forbidden);
    }

    // Look up the target user by email
    let target_user_id: Option<Uuid> = sqlx::query_scalar!(
        "SELECT id FROM users WHERE email = $1 AND status = 'active'",
        body.email,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    let target_user_id = target_user_id
        .ok_or_else(|| AppError::NotFound("no active user with that email address".into()))?;

    // Upsert membership — if they're already a member, update their role
    sqlx::query!(
        r#"
        INSERT INTO memberships (user_id, organization_id, role, invited_by)
        VALUES ($1, $2, $3, $4)
        ON CONFLICT (user_id, organization_id)
        DO UPDATE SET role = EXCLUDED.role
        "#,
        target_user_id,
        org_id,
        body.role,
        user.id,
    )
    .execute(&state.db)
    .await
    .map_err(|e| {
        if e.to_string().contains("unique") || e.to_string().contains("conflict") {
            AppError::Conflict("user is already a member".into())
        } else {
            AppError::Database(e)
        }
    })?;

    tracing::info!(
        inviter_id = %user.id,
        invitee_id = %target_user_id,
        org_id     = %org_id,
        role       = %body.role,
        "member invited"
    );

    Ok(Json(json!({
        "user_id": target_user_id,
        "role":    body.role,
        "org_id":  org_id,
    })))
}

// ── DELETE /v1/organizations/:id/members/:user_id ─────────────────────────────
/// Remove a member from the organization.
/// Owner may remove anyone. Members may remove themselves.

async fn remove_member_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path((org_id, target_user_id)): Path<(Uuid, Uuid)>,
) -> Result<(StatusCode, Json<serde_json::Value>), AppError> {
    // Cannot remove the last owner
    let owner_count: i64 = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM memberships WHERE organization_id = $1 AND role = 'owner'",
        org_id
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(0);

    // Check if target is an owner
    let target_role: Option<String> = sqlx::query_scalar!(
        "SELECT role FROM memberships WHERE user_id = $1 AND organization_id = $2",
        target_user_id, org_id
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    let target_role = target_role.ok_or_else(|| AppError::NotFound("member not found".into()))?;

    // Only owner can remove other members; anyone can remove themselves
    if target_user_id != user.id {
        require_role(&state.db, user.id, org_id, OrgRole::Owner).await?;
    }

    // Prevent removing the last owner
    if target_role == "owner" && owner_count <= 1 {
        return Err(AppError::Validation(
            "cannot remove the last owner of an organization".into()
        ));
    }

    let affected = sqlx::query!(
        "DELETE FROM memberships WHERE user_id = $1 AND organization_id = $2",
        target_user_id, org_id
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        return Err(AppError::NotFound("member not found".into()));
    }

    tracing::info!(
        actor_id   = %user.id,
        removed_id = %target_user_id,
        org_id     = %org_id,
        "member removed"
    );

    Ok((StatusCode::NO_CONTENT, Json(json!({ "removed": true }))))
}

// ── PATCH /v1/organizations/:id/members/:user_id ──────────────────────────────
/// Change a member's role.
/// Only Owner may change roles. Anti-escalation enforced.

#[derive(Debug, Deserialize, Validate)]
struct ChangeRoleInput {
    #[validate(custom(function = "crate::validation::valid_org_role"))]
    role: String,
}

async fn change_role_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path((org_id, target_user_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<ChangeRoleInput>,
) -> Result<Json<serde_json::Value>, AppError> {
    body.validate().map_err(|e| AppError::Validation(e.to_string()))?;

    // Only owner can change roles
    require_role(&state.db, user.id, org_id, OrgRole::Owner).await?;

    // Prevent removing the last owner via role change
    if body.role != "owner" {
        let owner_count: i64 = sqlx::query_scalar!(
            "SELECT COUNT(*) FROM memberships WHERE organization_id = $1 AND role = 'owner'",
            org_id
        )
        .fetch_one(&state.db)
        .await
        .map_err(AppError::Database)?
        .unwrap_or(0);

        let target_is_owner: bool = sqlx::query_scalar!(
            "SELECT role = 'owner' FROM memberships WHERE user_id = $1 AND organization_id = $2",
            target_user_id, org_id
        )
        .fetch_optional(&state.db)
        .await
        .map_err(AppError::Database)?
        .unwrap_or(Some(false))
        .unwrap_or(false);

        if target_is_owner && owner_count <= 1 {
            return Err(AppError::Validation(
                "cannot change the role of the last owner".into()
            ));
        }
    }

    let affected = sqlx::query!(
        "UPDATE memberships SET role = $3 WHERE user_id = $1 AND organization_id = $2",
        target_user_id, org_id, body.role
    )
    .execute(&state.db)
    .await
    .map_err(AppError::Database)?;

    if affected.rows_affected() == 0 {
        return Err(AppError::NotFound("member not found".into()));
    }

    tracing::info!(
        actor_id   = %user.id,
        target_id  = %target_user_id,
        org_id     = %org_id,
        new_role   = %body.role,
        "member role changed"
    );

    Ok(Json(json!({
        "user_id": target_user_id,
        "role":    body.role,
        "org_id":  org_id,
    })))
}

// ── GET /v1/organizations/:id/quota ──────────────────────────────────────────

async fn quota_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, AppError> {
    // Must be a member to read quota
    let is_member = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM memberships WHERE user_id=$1 AND organization_id=$2)",
        user.id, id
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(false);

    if !is_member {
        return Err(AppError::NotFound("organization not found".into()));
    }

    // Total channels owned by this org (quota is per channel record, not per live stream)
    let current_streams: i64 = sqlx::query_scalar!(
        r#"
        SELECT COUNT(*)
        FROM   streams
        WHERE  organization_id = $1
          AND  deleted_at IS NULL
        "#,
        id,
    )
    .fetch_one(&state.db)
    .await
    .map_err(AppError::Database)?
    .unwrap_or(0);

    // Read quota limit — if no row, treat as unlimited (null → max).
    // fetch_optional returns Option<T>; no .flatten() needed.
    let max_concurrent_streams: Option<i32> = sqlx::query_scalar!(
        "SELECT max_concurrent_streams FROM organization_quotas WHERE organization_id = $1",
        id,
    )
    .fetch_optional(&state.db)
    .await
    .map_err(AppError::Database)?;

    Ok(Json(json!({
        "organization_id":        id,
        "max_concurrent_streams": max_concurrent_streams.unwrap_or(i32::MAX),
        "current_streams":        current_streams,
    })))
}
