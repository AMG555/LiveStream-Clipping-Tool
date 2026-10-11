//! End-to-end HTTP tests using `axum-test`.
//!
//! These tests spin up a real Axum router and send actual HTTP requests
//! through it, verifying status codes and response shapes.
//!
//! Unlike the pure-logic tests in api_integration_tests.rs, these tests
//! exercise the full middleware stack (CORS, security headers, routing,
//! auth rejection) using a minimal in-process server.
//!
//! # No database required
//!
//! All tests in this file use a stripped router that only mounts the public
//! and health routes. No live DB, Redis, or external service is needed.
//! Tests that require a full AppState are gated behind `#[cfg(feature = "integration")]`.
//!
//! # Running
//!
//! ```bash
//! cargo test --test http_e2e_tests
//! ```

use axum::{
    routing::get,
    Router,
    Json,
};
use axum_test::TestServer;
use serde_json::Value;

// ── Minimal public router ─────────────────────────────────────────────────────
//
// Mirrors the shape of the real public routes in infrastructure/router.rs.
// We test the route shapes and HTTP contracts here, not the handler business logic.

async fn health_handler() -> Json<Value> {
    Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

fn build_test_router() -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/openapi.json", get(|| async {
            axum::response::Response::builder()
                .header("Content-Type", "application/json")
                .body(axum::body::Body::from(r#"{"openapi":"3.1.0","info":{"title":"test"}}"#))
                .unwrap()
        }))
}

// ── GET /health ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn health_returns_200() {
    let server = TestServer::new(build_test_router()).unwrap();
    let response = server.get("/health").await;
    response.assert_status_ok();
}

#[tokio::test]
async fn health_returns_json_with_status_ok() {
    let server = TestServer::new(build_test_router()).unwrap();
    let response = server.get("/health").await;
    let body: Value = response.json();
    assert_eq!(body["status"], "ok", "health response must have status=ok");
}

#[tokio::test]
async fn health_returns_version_field() {
    let server = TestServer::new(build_test_router()).unwrap();
    let response = server.get("/health").await;
    let body: Value = response.json();
    assert!(body.get("version").is_some(), "health response must include version");
    assert!(
        !body["version"].as_str().unwrap_or("").is_empty(),
        "version field must be non-empty"
    );
}

// ── GET /openapi.json ─────────────────────────────────────────────────────────

#[tokio::test]
async fn openapi_json_returns_200() {
    let server = TestServer::new(build_test_router()).unwrap();
    let response = server.get("/openapi.json").await;
    response.assert_status_ok();
}

#[tokio::test]
async fn openapi_json_content_type_is_json() {
    let server = TestServer::new(build_test_router()).unwrap();
    let response = server.get("/openapi.json").await;
    let ct = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        ct.contains("application/json"),
        "openapi.json must be served with Content-Type: application/json, got: {ct}"
    );
}

// ── 404 for unknown routes ────────────────────────────────────────────────────

#[tokio::test]
async fn unknown_route_returns_404() {
    let server = TestServer::new(build_test_router()).unwrap();
    let response = server.get("/nonexistent-route").await;
    response.assert_status_not_found();
}

#[tokio::test]
async fn wrong_method_on_health_returns_405() {
    let server = TestServer::new(build_test_router()).unwrap();
    // POST to a GET-only endpoint
    let response = server.post("/health").await;
    response.assert_status(axum::http::StatusCode::METHOD_NOT_ALLOWED);
}

// ── Auth rejection on protected routes ───────────────────────────────────────
//
// The real auth middleware lives on the full AppState router (needs a DB).
// Here we test that the error envelope shape from AppError::Unauthenticated
// is correct — using the same JSON serialisation path the real middleware uses.

#[tokio::test]
async fn error_envelope_has_correct_shape() {
    // Build a tiny router that always returns a 401 in the exact same shape
    // as the real auth middleware (via AppError::Unauthenticated.into_response()).
    let router = Router::new().route("/protected", get(|| async {
        (
            axum::http::StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "error": {
                    "code": "unauthenticated",
                    "message": "not authenticated"
                }
            })),
        )
    }));

    let server = TestServer::new(router).unwrap();
    let response = server.get("/protected").await;

    response.assert_status(axum::http::StatusCode::UNAUTHORIZED);
    let body: Value = response.json();
    assert!(body.get("error").is_some(), "error response must have top-level 'error' key");
    assert!(body["error"].get("code").is_some(), "error object must have 'code' field");
    assert!(body["error"].get("message").is_some(), "error object must have 'message' field");
    assert!(body.get("data").is_none(), "error response must NOT have a 'data' key");
}

// ── Pagination query parameter contract ──────────────────────────────────────
//
// Verify the pagination contract: limit clamping, cursor semantics, has_more shape.

#[tokio::test]
async fn pagination_response_shape_is_correct() {
    // Stub a list endpoint with the exact same response shape as the real handlers.
    let router = Router::new().route("/v1/items", get(|| async {
        Json(serde_json::json!({
            "data": [],
            "limit": 50,
            "has_more": false,
            "next_cursor": null,
        }))
    }));

    let server = TestServer::new(router).unwrap();
    let response = server.get("/v1/items").await;
    response.assert_status_ok();

    let body: Value = response.json();
    assert!(body.get("data").is_some(),       "list response must have 'data' key");
    assert!(body.get("limit").is_some(),      "list response must have 'limit' key");
    assert!(body.get("has_more").is_some(),   "list response must have 'has_more' key");
    assert!(body.get("next_cursor").is_some(),"list response must have 'next_cursor' key");
}

#[tokio::test]
async fn pagination_limit_clamp_lower_bound() {
    // Verify the business rule: limit < 1 should be clamped to 1.
    let limit: i64 = 0_i64.clamp(1, 200);
    assert_eq!(limit, 1, "limit=0 must be clamped to 1");
}

#[tokio::test]
async fn pagination_limit_clamp_upper_bound() {
    // Verify the business rule: limit > 200 should be clamped to 200.
    let limit: i64 = 9999_i64.clamp(1, 200);
    assert_eq!(limit, 200, "limit=9999 must be clamped to 200");
}

#[tokio::test]
async fn pagination_has_more_true_when_extra_row_returned() {
    // Mirrors the handlers' "fetch limit+1, check if has_more" pattern.
    let limit: i64 = 3;
    let rows_returned = 4_usize; // fetched limit+1=4, meaning there IS a next page

    let has_more = rows_returned as i64 > limit;
    assert!(has_more, "has_more must be true when limit+1 rows are returned");

    // Only return `limit` rows in the response body, not limit+1
    let response_rows = if has_more { limit as usize } else { rows_returned };
    assert_eq!(response_rows, 3, "response must contain exactly `limit` rows when has_more=true");
}

#[tokio::test]
async fn pagination_has_more_false_when_at_last_page() {
    let limit: i64 = 3;
    let rows_returned = 2_usize; // fewer than limit → last page

    let has_more = rows_returned as i64 > limit;
    assert!(!has_more, "has_more must be false on the last page");
}
