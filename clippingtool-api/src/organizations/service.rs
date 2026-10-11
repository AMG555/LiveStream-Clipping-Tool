//! Business logic for the organizations domain.
//!
//! This service layer extracts testable, handler-independent logic from
//! `organizations/handlers.rs`. Handlers call these methods and deal
//! only with HTTP concerns (request parsing, response serialization).
//!
//! # What belongs here
//! - Slug uniqueness validation
//! - Default quota provisioning for new organizations
//! - Membership helper queries (reusable by other domains)
//!
//! # What stays in handlers
//! - Axum extractors and response construction
//! - RBAC role checks (require AppState)

use sqlx::PgPool;
use uuid::Uuid;

use crate::errors::AppError;

pub struct OrganizationsService {
    db: PgPool,
}

impl OrganizationsService {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    /// Check whether a slug is already taken in the organizations table.
    ///
    /// Returns `Ok(())` if the slug is available, or
    /// `Err(AppError::Conflict)` if it is already in use.
    pub async fn assert_slug_available(&self, slug: &str) -> Result<(), AppError> {
        let exists: bool = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM organizations WHERE slug = $1 AND deleted_at IS NULL)",
            slug,
        )
        .fetch_one(&self.db)
        .await
        .map_err(AppError::Database)?
        .unwrap_or(false);

        if exists {
            return Err(AppError::Conflict(format!(
                "an organization with slug '{}' already exists", slug
            )));
        }
        Ok(())
    }

    /// Check whether a user is a member of an organization.
    ///
    /// Returns `true` if the user has any membership role in the org,
    /// `false` otherwise. Does not distinguish between roles.
    pub async fn is_member(&self, user_id: Uuid, org_id: Uuid) -> Result<bool, AppError> {
        let exists: bool = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM memberships WHERE user_id = $1 AND organization_id = $2)",
            user_id,
            org_id,
        )
        .fetch_one(&self.db)
        .await
        .map_err(AppError::Database)?
        .unwrap_or(false);
        Ok(exists)
    }

    /// Provision a default quota record for a newly created organization.
    ///
    /// Creates a row in `organization_quotas` with conservative defaults
    /// if no quota record exists yet. This is idempotent — safe to call
    /// multiple times for the same org (ON CONFLICT DO NOTHING).
    ///
    /// Default values:
    ///   - `max_concurrent_streams`: 3
    pub async fn provision_default_quota(&self, org_id: Uuid) -> Result<(), AppError> {
        sqlx::query!(
            r#"
            INSERT INTO organization_quotas (organization_id, max_concurrent_streams)
            VALUES ($1, 3)
            ON CONFLICT (organization_id) DO NOTHING
            "#,
            org_id,
        )
        .execute(&self.db)
        .await
        .map_err(AppError::Database)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    // Unit tests for pure functions. DB-dependent methods are covered by
    // integration tests that run against a test database.

    #[test]
    fn placeholder() {
        // No pure functions to unit-test in this service yet.
        // Integration tests in tests/api_integration_tests.rs cover the DB path.
    }
}
