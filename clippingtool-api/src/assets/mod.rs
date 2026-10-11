//! Assets domain — uploaded media file management, R2 presigned URL generation.
//!
//! Handlers: `handlers.rs` — full implementation (upload URL generation + asset CRUD).
//! Service:  `service.rs`  — Phase 2 placeholder; current logic is inline in handlers.
//! Repo:     `repository.rs` — Phase 2 placeholder; current queries are inline via sqlx.
pub mod handlers;
pub mod service;
pub mod repository;
