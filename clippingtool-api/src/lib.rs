//! ClippingTool API — library target.
//!
//! This lib.rs exists solely to expose internal modules for integration tests
//! and for `cargo sqlx prepare` offline query cache generation.
//! The application entry point remains `src/main.rs` (`[[bin]]`).

pub mod admin;
pub mod assets;
pub mod audit;
pub mod auth;
pub mod autoscaler;
pub mod branding;
pub mod clips;
pub mod config;
pub mod consent;
pub mod crypto;
pub mod dashboard;
pub mod data_rights;
pub mod db;
pub mod destinations;
pub mod dev;
pub mod dvr_archiver;
pub mod errors;
pub mod events;
pub mod infrastructure;
pub mod jobs;
pub mod media_node_provisioner;
pub mod media_nodes;
pub mod media_orchestrator;
pub mod metrics;
pub mod notifications;
pub mod openapi;
pub mod organizations;
pub mod publishing;
pub mod queue_snapshot;
pub mod recordings;
pub mod roles;
pub mod streams;
pub mod usage_metering;
pub mod users;
pub mod validation;
pub mod workers;
