//! Streams domain — live channel CRUD, start/stop, stream key rotation.
//!
//! Handlers: `handlers.rs` — full implementation (CRUD + start/stop/rotate-key).
//! Service:  `service.rs`  — Phase 2 placeholder; current logic is inline in handlers.
//! Repo:     `repository.rs` — Phase 2 placeholder; current queries are inline via sqlx.
pub mod handlers;
pub mod service;
pub mod repository;
