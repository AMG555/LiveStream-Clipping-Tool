//! Shared API response envelope types.
//!
//! Every successful API response is wrapped in `ApiResponse<T>`.
//! Every error response is wrapped in `ApiErrorResponse`.

use serde::{Deserialize, Serialize};

use crate::errors::ErrorCode;

/// Standard success response envelope.
///
/// # Example JSON
/// ```json
/// {
///   "data": { "id": "...", "name": "..." }
/// }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiResponse<T> {
    pub data: T,
}

impl<T> ApiResponse<T> {
    pub fn new(data: T) -> Self {
        Self { data }
    }
}

/// Standard error response envelope.
///
/// # Example JSON
/// ```json
/// {
///   "error": {
///     "code": "VALIDATION_ERROR",
///     "message": "Title is required",
///     "details": null
///   }
/// }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiErrorResponse {
    pub error: ApiError,
}

/// The error detail object inside `ApiErrorResponse`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }
}

/// Paginated list response envelope.
///
/// # Example JSON
/// ```json
/// {
///   "data": [...],
///   "pagination": {
///     "page": 1,
///     "page_size": 20,
///     "total_items": 142,
///     "total_pages": 8
///   }
/// }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaginatedResponse<T> {
    pub data: Vec<T>,
    pub pagination: PaginationMeta,
}

/// Pagination metadata included in list responses.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaginationMeta {
    pub page: u32,
    pub page_size: u32,
    pub total_items: u64,
    pub total_pages: u32,
}

impl PaginationMeta {
    pub fn new(page: u32, page_size: u32, total_items: u64) -> Self {
        let total_pages = if page_size == 0 {
            0
        } else {
            ((total_items as f64) / (page_size as f64)).ceil() as u32
        };
        Self {
            page,
            page_size,
            total_items,
            total_pages,
        }
    }
}
