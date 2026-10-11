//! Organizations domain — multi-tenant org CRUD, membership, invite management.
//!
//! Handlers: `handlers.rs` — full implementation (org CRUD + member management).
//! Service:  `service.rs`  — Phase 2 placeholder; current logic is inline in handlers.
//! Repo:     `repository.rs` — Phase 2 placeholder; current queries are inline via sqlx.
pub mod handlers;
pub mod service;
pub mod repository;
