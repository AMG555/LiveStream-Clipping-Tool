//! Auth repository — user sync between Supabase Auth and local PostgreSQL.
//!
//! The `users` table is the application's user profile store.
//! It is linked to Supabase Auth via `auth_user_id` (= `auth.users.id` UUID).
//!
//! Two sync mechanisms:
//!   1. **Postgres trigger** (migration 011): `on_auth_user_created` fires on
//!      `auth.users` INSERT and creates a matching `public.users` row automatically.
//!      This covers signups that happen outside the API (e.g. social login via UI).
//!
//!   2. **JIT upsert** on first authenticated API request (this file): handles the
//!      case where the trigger fires but the user hasn't yet hit the API.
//!      Also handles user profile updates (email changes, display_name updates).
//!
//! ClippingTool never stores passwords. Supabase Auth owns all credential storage.
//! We only store: `auth_user_id`, `email`, `display_name`, `status`.

use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    auth::middleware::{AuthUser, SupabaseClaims},
    errors::AppError,
};

pub struct AuthRepository {
    db: PgPool,
}

impl AuthRepository {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    /// Authenticate a user from their Supabase JWT claims with strict closed registration.
    ///
    /// 1. If user already exists by `auth_user_id`: allow login.
    /// 2. If user exists by `email` (pre-created by Platform Admin or Org Owner invite):
    ///    link their `auth_user_id` and allow login.
    /// 3. If email is in `PLATFORM_ADMIN_EMAILS`: auto-provision platform super admin.
    /// 4. Otherwise: reject with `AppError::Forbidden` (public self-registration closed).
    pub async fn authenticate_from_claims(
        &self,
        claims: &SupabaseClaims,
        is_platform_admin: bool,
    ) -> Result<AuthUser, AppError> {
        let email = claims
            .email
            .clone()
            .unwrap_or_else(|| format!("{}@supabase.placeholder", claims.sub));
        let display_name = claims.display_name();

        // 1. Check if user already exists by auth_user_id — update name/email on every login
        // so profile changes in Supabase (e.g. user updates their full_name) propagate here.
        let by_auth_id = sqlx::query!(
            r#"
            UPDATE users
            SET    email        = COALESCE($2, email),
                   display_name = COALESCE($3, display_name),
                   updated_at   = NOW()
            WHERE  auth_user_id = $1
              AND  status != 'deactivated'
            RETURNING id, auth_user_id, email, display_name, status
            "#,
            claims.sub,
            claims.email.as_deref(),
            display_name.as_deref(),
        )
        .fetch_optional(&self.db)
        .await
        .map_err(AppError::Database)?;

        if let Some(user_row) = by_auth_id {
            if user_row.status == "deactivated" {
                return Err(AppError::NotFound("account not found or deactivated".into()));
            }
            return Ok(AuthUser {
                id:           user_row.id,
                auth_user_id: user_row.auth_user_id.unwrap_or_else(|| claims.sub.clone()),
                email:        user_row.email,
                display_name: user_row.display_name,
            });
        }

        // 2. Check if pre-created/invited by email (e.g. Master Account created by Admin)
        let by_email = sqlx::query!(
            "SELECT id, auth_user_id, email, display_name, status FROM users WHERE LOWER(email) = LOWER($1)",
            email,
        )
        .fetch_optional(&self.db)
        .await
        .map_err(AppError::Database)?;

        if let Some(user_row) = by_email {
            if user_row.status == "deactivated" {
                return Err(AppError::NotFound("account not found or deactivated".into()));
            }
            // Link Supabase auth_user_id to pre-provisioned user
            let updated = sqlx::query!(
                r#"
                UPDATE users
                SET auth_user_id = $1,
                    display_name = COALESCE($2, display_name),
                    updated_at   = NOW()
                WHERE id = $3
                RETURNING id, auth_user_id, email, display_name
                "#,
                claims.sub,
                display_name,
                user_row.id,
            )
            .fetch_one(&self.db)
            .await
            .map_err(AppError::Database)?;

            return Ok(AuthUser {
                id:           updated.id,
                auth_user_id: updated.auth_user_id.unwrap_or_else(|| claims.sub.clone()),
                email:        updated.email,
                display_name: updated.display_name,
            });
        }

        // 3. Platform super administrator auto-provisioning
        if is_platform_admin {
            let admin_row = sqlx::query!(
                r#"
                INSERT INTO users (auth_user_id, email, display_name, status)
                VALUES ($1, $2, $3, 'active')
                ON CONFLICT (email) DO UPDATE
                    SET auth_user_id = EXCLUDED.auth_user_id,
                        updated_at   = NOW()
                RETURNING id, auth_user_id, email, display_name
                "#,
                claims.sub,
                email,
                display_name,
            )
            .fetch_one(&self.db)
            .await
            .map_err(AppError::Database)?;

            return Ok(AuthUser {
                id:           admin_row.id,
                auth_user_id: admin_row.auth_user_id.unwrap_or_else(|| claims.sub.clone()),
                email:        admin_row.email,
                display_name: admin_row.display_name,
            });
        }

        // 4. Closed Registration: Reject unknown uninvited users
        tracing::warn!(email = %email, "unregistered user attempted login — closed registration enforced");
        Err(AppError::Forbidden)
    }

    /// Legacy / fallback JIT provisioning path.
    pub async fn find_or_create_from_claims(
        &self,
        claims: &SupabaseClaims,
    ) -> Result<AuthUser, sqlx::Error> {
        let email = claims
            .email
            .clone()
            .unwrap_or_else(|| format!("{}@supabase.placeholder", claims.sub));
        let display_name = claims.display_name();

        let row = sqlx::query!(
            r#"
            INSERT INTO users (auth_user_id, email, display_name, status)
            VALUES ($1, $2, $3, 'active')
            ON CONFLICT (auth_user_id) DO UPDATE
                SET email        = EXCLUDED.email,
                    display_name = COALESCE(EXCLUDED.display_name, users.display_name),
                    updated_at   = NOW()
            RETURNING id, auth_user_id, email, display_name
            "#,
            claims.sub,
            email,
            display_name,
        )
        .fetch_one(&self.db)
        .await?;

        Ok(AuthUser {
            id:           row.id,
            auth_user_id: row.auth_user_id.unwrap_or_else(|| claims.sub.clone()),
            email:        row.email,
            display_name: row.display_name,
        })
    }

    /// Find a user by their Supabase Auth user ID. Returns `None` if not found.
    pub async fn find_by_auth_id(
        &self,
        auth_user_id: &str,
    ) -> Result<Option<AuthUser>, sqlx::Error> {
        let row = sqlx::query!(
            r#"
            SELECT id, auth_user_id, email, display_name
            FROM users
            WHERE auth_user_id = $1
              AND status != 'deactivated'
            "#,
            auth_user_id,
        )
        .fetch_optional(&self.db)
        .await?;

        Ok(row.map(|r| AuthUser {
            id:           r.id,
            auth_user_id: r.auth_user_id.unwrap_or_else(|| auth_user_id.to_string()),
            email:        r.email,
            display_name: r.display_name,
        }))
    }

    /// Upsert a user from an external sync source (e.g. admin import tool).
    ///
    /// This is NOT called from the Supabase Auth trigger path — that's handled
    /// by the `handle_supabase_auth_user_created()` Postgres function.
    /// Use this for programmatic user management via the Supabase Auth admin API.
    pub async fn upsert_by_auth_id(
        &self,
        auth_user_id: &str,
        email:        &str,
        display_name: Option<&str>,
    ) -> Result<Uuid, sqlx::Error> {
        let row = sqlx::query!(
            r#"
            INSERT INTO users (auth_user_id, email, display_name, status)
            VALUES ($1, $2, $3, 'active')
            ON CONFLICT (auth_user_id) DO UPDATE
                SET email        = EXCLUDED.email,
                    display_name = COALESCE(EXCLUDED.display_name, users.display_name),
                    updated_at   = NOW()
            RETURNING id
            "#,
            auth_user_id,
            email,
            display_name,
        )
        .fetch_one(&self.db)
        .await?;

        Ok(row.id)
    }

    /// Deactivate a user by Supabase Auth ID (called when user is deleted in Supabase Auth).
    ///
    /// Soft-delete only — preserves audit trail and associated content.
    /// This can be triggered by a Postgres trigger on `auth.users` DELETE
    /// or by an admin action via the Supabase Auth admin API.
    pub async fn deactivate_by_auth_id(
        &self,
        auth_user_id: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query!(
            r#"
            UPDATE users
            SET status     = 'deactivated',
                updated_at = NOW()
            WHERE auth_user_id = $1
            "#,
            auth_user_id,
        )
        .execute(&self.db)
        .await?;

        Ok(())
    }
}
