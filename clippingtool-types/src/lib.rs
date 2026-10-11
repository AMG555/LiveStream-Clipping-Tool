//! ClippingTool shared types.
//!
//! This crate is the contract layer between `clippingtool-api` (which enqueues jobs)
//! and `clippingtool-worker` (which consumes them). It also holds shared API response
//! types used across the platform.
//!
//! # Dependency policy
//!
//! This crate must have minimal dependencies. It must NOT depend on:
//! - Any database driver (sqlx, diesel)
//! - Any HTTP framework (axum, reqwest)
//! - Redis clients
//! - Tokio (no async code here)
//!
//! It is pure data types + serialization only.
//!
//! # Adding a new job type
//!
//! 1. Add a new struct in `src/jobs/`
//! 2. Add the struct to `src/jobs/mod.rs` re-exports
//! 3. Add the queue name constant to `src/queues.rs`
//! 4. Add a `JobPayload` variant in `src/jobs/mod.rs`
//! 5. Bump the crate version (minor if additive, major if breaking)
//! 6. Update `CHANGELOG.md`
//! 7. Update `clippingtool-api` and `clippingtool-worker` dependencies

pub mod api;
pub mod errors;
pub mod ids;
pub mod jobs;
pub mod queues;
