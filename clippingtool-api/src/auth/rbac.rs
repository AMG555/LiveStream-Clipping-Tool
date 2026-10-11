//! Role-based access control helpers for Axum handlers.
//!
//! # Design
//! Authorization is enforced in two layers:
//!
//! 1. **Rust application layer** (this module) — checked first, fast-fail.
//!    Queries the `memberships` table for the user's role, compares against
//!    the minimum required role, and returns `AppError::Forbidden` immediately.
//!
//! 2. **PostgreSQL RLS layer** (migration 006) — defense-in-depth.
//!    Even if a Rust check were bypassed, the DB policy would deny the write.
//!
//! # Usage
//!
//! ```ignore
//! use crate::auth::rbac::{require_role, OrgRole};
//!
//! // In a handler:
//! require_role(&state.db, user.id, org_id, OrgRole::Administrator).await?;
//! ```
//!
//! # Role hierarchy
//! `Owner` > `Administrator` > `Editor` > `Publisher`
//!
//! `require_role(… OrgRole::Editor)` passes for Editor, Administrator, and Owner.

use sqlx::PgPool;
use uuid::Uuid;

use crate::errors::AppError;

// ── Role enum ─────────────────────────────────────────────────────────────────

/// Role values — must match `memberships.role` CHECK constraint in DB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OrgRole {
    Publisher     = 0,
    Editor        = 1,
    Administrator = 2,
    Owner         = 3,
}

impl OrgRole {
    /// Parse from the DB string representation.
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "publisher"     => Some(Self::Publisher),
            "editor"        => Some(Self::Editor),
            "administrator" => Some(Self::Administrator),
            "owner"         => Some(Self::Owner),
            _               => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Publisher     => "publisher",
            Self::Editor        => "editor",
            Self::Administrator => "administrator",
            Self::Owner         => "owner",
        }
    }
}

impl std::fmt::Display for OrgRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

// ── Core enforcement helper ───────────────────────────────────────────────────

/// Verify that `user_id` is a member of `org_id` with at least `min_role`.
///
/// Returns `Ok(OrgRole)` (the user's actual role) if the check passes.
/// Returns `Err(AppError::Forbidden)` if the role is insufficient.
/// Returns `Err(AppError::NotFound)` if the user is not a member at all
/// (to avoid leaking org existence to non-members).
///
/// # Performance
/// Single indexed query: `memberships(user_id, organization_id)`.
/// This is O(1) with the existing unique constraint.
pub async fn require_role(
    db:       &PgPool,
    user_id:  Uuid,
    org_id:   Uuid,
    min_role: OrgRole,
) -> Result<OrgRole, AppError> {
    let role_str: Option<String> = sqlx::query_scalar!(
        "SELECT role FROM memberships WHERE user_id = $1 AND organization_id = $2",
        user_id,
        org_id,
    )
    .fetch_optional(db)
    .await
    .map_err(AppError::Database)?;

    match role_str {
        None => Err(AppError::NotFound("organization not found".into())),
        Some(r) => {
            let r: String = r;
            let role = OrgRole::from_str(&r).ok_or_else(|| {
                tracing::error!(role = %r, "unknown role value in memberships table");
                AppError::Internal(anyhow::anyhow!("unknown role: {}", r))
            })?;

            if role >= min_role {
                Ok(role)
            } else {
                tracing::warn!(
                    user_id = %user_id,
                    org_id  = %org_id,
                    actual_role  = %role,
                    required_role = %min_role,
                    "insufficient role — access denied"
                );
                Err(AppError::Forbidden)
            }
        }
    }
}

/// Check membership without requiring a minimum role.
/// Returns `Some(OrgRole)` if a member, `None` if not.
pub async fn get_membership_role(
    db:      &PgPool,
    user_id: Uuid,
    org_id:  Uuid,
) -> Result<Option<OrgRole>, AppError> {
    let role_str: Option<String> = sqlx::query_scalar!(
        "SELECT role FROM memberships WHERE user_id = $1 AND organization_id = $2",
        user_id,
        org_id,
    )
    .fetch_optional(db)
    .await
    .map_err(AppError::Database)?;

    Ok(role_str.and_then(|r| { let r: String = r; OrgRole::from_str(&r) }))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_ordering() {
        assert!(OrgRole::Owner > OrgRole::Administrator);
        assert!(OrgRole::Administrator > OrgRole::Editor);
        assert!(OrgRole::Editor > OrgRole::Publisher);
    }

    #[test]
    fn role_roundtrip() {
        for (s, r) in [
            ("owner",         OrgRole::Owner),
            ("administrator", OrgRole::Administrator),
            ("editor",        OrgRole::Editor),
            ("publisher",     OrgRole::Publisher),
        ] {
            assert_eq!(OrgRole::from_str(s), Some(r));
            assert_eq!(r.as_str(), s);
        }
    }

    #[test]
    fn unknown_role_returns_none() {
        assert_eq!(OrgRole::from_str("superadmin"), None);
        assert_eq!(OrgRole::from_str(""), None);
    }
}
