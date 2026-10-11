//! Auth service — higher-level auth operations.
//!
//! With Supabase Auth as the auth provider, this module is intentionally thin.
//! Complex auth logic (login, register, MFA, password reset, OAuth) lives in
//! Supabase Auth and is never handled by this service.
//!
//! This service handles operations that require combining Supabase Auth identity
//! with ClippingTool application state.

use sqlx::PgPool;
use tracing::instrument;

use crate::auth::repository::AuthRepository;

pub struct AuthService {
    repo: AuthRepository,
}

impl AuthService {
    pub fn new(db: PgPool) -> Self {
        Self {
            repo: AuthRepository::new(db),
        }
    }

    /// Verify that an `auth_user_id` (Supabase Auth UUID) maps to an active user in this system.
    /// Returns `None` if the user does not exist or is deactivated.
    #[instrument(skip(self))]
    pub async fn active_user_by_auth_id(
        &self,
        auth_user_id: &str,
    ) -> Result<Option<crate::auth::middleware::AuthUser>, sqlx::Error> {
        self.repo.find_by_auth_id(auth_user_id).await
    }
}
