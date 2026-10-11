//! Media nodes domain — MediaMTX node health, admin controls, capacity reporting.
//!
//! Handlers: `handlers.rs` — full implementation (node health + admin endpoints).
//! Service:  `service.rs`  — Phase 2 placeholder; current logic is inline in handlers.
//! Repo:     `repository.rs` — Phase 2 placeholder; current queries are inline via sqlx.
pub mod handlers;
pub mod service;
pub mod repository;
