//! Jobs domain — processing job status queries (clip, thumbnail, transcode jobs).
//!
//! Handlers: `handlers.rs` — full implementation (job status + retry endpoints).
//! Service:  `service.rs`  — Phase 2 placeholder; current logic is inline in handlers.
//! Repo:     `repository.rs` — Phase 2 placeholder; current queries are inline via sqlx.
pub mod handlers;
pub mod service;
pub mod repository;
