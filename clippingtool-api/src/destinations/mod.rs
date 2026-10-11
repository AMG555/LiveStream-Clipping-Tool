//! Destinations domain — YouTube/Facebook and other RTMP push destination CRUD.
//!
//! Handlers: `handlers.rs` — full implementation (destination CRUD + credential management).
//! Service:  `service.rs`  — Phase 2 placeholder; current logic is inline in handlers.
//! Repo:     `repository.rs` — Phase 2 placeholder; current queries are inline via sqlx.
pub mod handlers;
pub mod service;
pub mod repository;
