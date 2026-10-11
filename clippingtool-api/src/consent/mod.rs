//! Consent domain — DPDP Act (India) compliance.
//!
//! This module implements the consent management layer required by the Digital
//! Personal Data Protection Act, 2023 (DPDP Act). It provides:
//!
//! - Recording user consent per-purpose (granular, not blanket)
//! - Storing consent records with IP address + user-agent for audit trail
//! - Withdrawing consent at any time
//! - Querying current consent state
//!
//! ## DPDP Act obligations satisfied
//!
//! - §6(1): Consent must be free, specific, informed, unconditional, unambiguous
//! - §6(4): Consent must be as easy to withdraw as to give
//! - §6(7): Records of consent must be maintained
//!
//! ## Architecture
//!
//! All consent mutations go through `service.rs` which calls `repository.rs`.
//! Handlers in `handlers.rs` are mounted at `POST /v1/consent` etc.

pub mod handlers;
pub mod repository;
pub mod service;
