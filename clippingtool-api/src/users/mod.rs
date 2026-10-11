//! Users domain — authenticated user profile (GET /me, PATCH /me).
//!
//! Handlers: `handlers.rs` — full implementation (get + update own profile).
//! Service:  `service.rs`  — Phase 2 placeholder; current logic is inline in handlers.
//! Repo:     `repository.rs` — Phase 2 placeholder; current queries are inline via sqlx.
pub mod handlers;
pub mod service;
pub mod repository;
