//! Recordings domain — segment ingest from MediaMTX, archive management, DVR queries.
//!
//! Handlers: `handlers.rs` — full implementation (segment ingest + archive endpoints).
//! Service:  `service.rs`  — Phase 2 placeholder; current logic is inline in handlers.
//! Repo:     `repository.rs` — Phase 2 placeholder; current queries are inline via sqlx.
pub mod handlers;
pub mod service;
pub mod repository;
