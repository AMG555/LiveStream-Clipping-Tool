//! Audit domain — queryable audit log.
//!
//! Audit writes come from two sources:
//!   1. DB triggers (DDL-level changes written directly by Postgres)
//!   2. Auth middleware (login, logout, token refresh events)
//!
//! The query API is exposed at GET /v1/audit — see handlers.rs.
pub mod handlers;
