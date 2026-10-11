//! Auth domain module.
//!
//! ClippingTool uses **Supabase Auth** as the identity provider. This module is
//! responsible for:
//!
//! 1. **JWT validation middleware** — validates Supabase Auth RS256 JWTs on every
//!    authenticated request. Validation is purely local (against cached JWKS).
//!    Zero Supabase API calls on the hot path.
//!
//! 2. **JWKS cache** — fetches Supabase Auth public keys once at startup and caches
//!    them in memory (DashMap). Refreshes automatically when an unknown `kid` is seen.
//!
//! 3. **User sync** — handled by a Postgres trigger (`handle_supabase_auth_user_created`)
//!    installed in migration 011. No HTTP webhook is required. See ADR-016.
//!
//! 4. **Authenticated user extractor** — `AuthUser` implements `FromRequestParts`
//!    so handlers can receive the authenticated user as a parameter:
//!    `async fn handler(user: AuthUser, ...) -> ...`
//!
//! See [ADR-016](../../../docs/adr/ADR-016-supabase-auth-migration.md) for migration
//! context and the rationale for replacing Clerk.

pub mod handlers;
pub mod jwks;
pub mod middleware;
pub mod rbac;
pub mod service;
pub mod repository;
pub mod webhook;
