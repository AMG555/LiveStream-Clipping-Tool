//! Shared error codes used in API responses.
//!
//! These codes appear in the `error.code` field of every API error response.
//! They are machine-readable and stable — clients may match on them.
//!
//! # Stability policy
//! - Existing codes are never removed or renamed (breaking change).
//! - New codes may be added in minor versions.
//! - See CHANGELOG.md for history.

use serde::{Deserialize, Serialize};

/// Machine-readable error code returned in API error responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    // ── Validation ──────────────────────────────────────────────────────────
    /// Request body or query parameters failed validation.
    ValidationError,
    /// A required field is missing.
    MissingField,
    /// A field value is outside the allowed range or format.
    InvalidValue,

    // ── Authentication ───────────────────────────────────────────────────────
    /// No valid authentication credentials provided.
    Unauthenticated,
    /// The provided credentials are invalid.
    InvalidCredentials,
    /// The JWT token has expired.
    TokenExpired,
    /// MFA verification required.
    MfaRequired,

    // ── Authorization ────────────────────────────────────────────────────────
    /// The authenticated user does not have permission for this action.
    Forbidden,
    /// The user is not a member of the requested organization.
    NotOrgMember,
    /// The user's role does not permit this action.
    InsufficientRole,

    // ── Resources ────────────────────────────────────────────────────────────
    /// The requested resource was not found.
    NotFound,
    /// A resource with this identifier already exists.
    AlreadyExists,
    /// The request conflicts with the current state of the resource.
    Conflict,
    /// Optimistic lock version mismatch — another editor saved first.
    VersionConflict,

    // ── Business logic ───────────────────────────────────────────────────────
    /// No healthy media node is available to accept new streams.
    NoAvailableMediaNode,
    /// The stream must be inactive before this operation.
    StreamMustBeInactive,
    /// The requested recording segments are not available (expired or not yet recorded).
    SegmentsUnavailable,
    /// The organization has reached its plan limit.
    PlanLimitReached,

    // ── Server ───────────────────────────────────────────────────────────────
    /// An unexpected server error occurred. Details are not exposed to clients.
    InternalError,
    /// The service is temporarily unavailable.
    ServiceUnavailable,
}
