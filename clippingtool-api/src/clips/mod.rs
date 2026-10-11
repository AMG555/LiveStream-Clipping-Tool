//! Clips domain module.
//!
//! Submodules:
//!   handlers   — HTTP route handlers (all 5 clip modes)
//!   service    — segment resolver, range validators, clip_last_n_range
//!   repository — low-level DB queries (stub — queries live in handlers for now)
pub mod handlers;
pub mod service;
pub mod repository;

