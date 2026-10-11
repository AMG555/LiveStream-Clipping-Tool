//! Data Rights domain — DPDP Act (India) §12-§16 compliance.
//!
//! Implements the data principal rights framework required by the DPDP Act, 2023:
//!
//! - §12 Right to information about personal data processing
//! - §13 Right to correction and erasure
//! - §14 Right to grievance redressal
//! - §15 Right to nominate
//! - §16 Duties of data principal
//!
//! Each right maps to a `DataRightType` that can be submitted via
//! `POST /v1/data-rights-requests`. Requests are acknowledged immediately and
//! processed by the operations team within 72 hours per §13(2).
//!
//! ## Request lifecycle
//!
//! ```text
//! SUBMITTED → ACKNOWLEDGED → IN_REVIEW → COMPLETED | REJECTED
//! ```

pub mod handlers;
pub mod repository;
pub mod service;
