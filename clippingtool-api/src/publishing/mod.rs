//! Publishing domain — schedule and execute publishing jobs to configured destinations.
//!
//! Handlers: `handlers.rs` — full implementation (publishing job CRUD + execution).
//! Service:  `service.rs`  — Phase 2 placeholder; current logic is inline in handlers.
//! Repo:     `repository.rs` — Phase 2 placeholder; current queries are inline via sqlx.
pub mod handlers;
pub mod service;
pub mod repository;
