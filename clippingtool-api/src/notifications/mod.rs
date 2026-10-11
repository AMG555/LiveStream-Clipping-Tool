//! Notifications domain — SSE notification stream for real-time UI updates.
//!
//! Handlers: `handlers.rs` — full implementation (SSE stream + read/clear endpoints).
//! Service:  `service.rs`  — Phase 2 placeholder; current logic is inline in handlers.
//! Repo:     `repository.rs` — Phase 2 placeholder; current queries are inline via sqlx.
pub mod handlers;
pub mod service;
pub mod repository;
