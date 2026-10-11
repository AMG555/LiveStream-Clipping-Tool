//! Authenticated Local Segment HTTP Server (DVR-09 Worker Read Path).
//!
//! Enables worker instances to retrieve recent (<12h) TS segments directly
//! from node NVMe over the private VPC network instead of incurring R2 egress latency.
//!
//! Endpoint:
//!   GET /segments/:stream_id/:filename
//! Headers:
//!   Authorization: Bearer <node_api_token>
//! Returns:
//!   200 OK + video/mp2t payload if present on NVMe
//!   404 Not Found if missing or pruned (worker then falls back to R2)
//!   401 Unauthorized if token does not match

use axum::{
    body::Body,
    extract::{Path as AxumPath, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use std::path::PathBuf;
use std::sync::Arc;
use tracing::{debug, warn};

#[derive(Clone)]
pub struct ReadServerState {
    pub recording_path: PathBuf,
    pub auth_token: String,
}

pub fn make_router(state: ReadServerState) -> Router {
    Router::new()
        .route("/segments/:stream_id/:filename", get(serve_segment))
        .with_state(Arc::new(state))
}

async fn serve_segment(
    AxumPath((stream_id, filename)): AxumPath<(String, String)>,
    headers: HeaderMap,
    State(state): State<Arc<ReadServerState>>,
) -> Response {
    // 1. Authenticate worker request
    let auth_header = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();

    let expected_bearer = format!("Bearer {}", state.auth_token);
    if !auth_header.eq(&expected_bearer) && !auth_header.eq(&state.auth_token) {
        return (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    }

    // Security check: filename must not contain traversal characters
    if filename.contains("..") || filename.contains('/') || filename.contains('\\') {
        return (StatusCode::BAD_REQUEST, "Invalid segment filename").into_response();
    }

    // 2. Locate local file
    let file_path = state.recording_path.join(&stream_id).join(&filename);
    if !file_path.exists() {
        debug!(stream = %stream_id, file = %filename, "segment not found locally; 404 to trigger r2 fallback");
        return (StatusCode::NOT_FOUND, "Segment not found on node NVMe").into_response();
    }

    // 3. Read and return file
    match tokio::fs::read(&file_path).await {
        Ok(data) => {
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, "video/mp2t"),
                    (header::CACHE_CONTROL, "public, max-age=3600, immutable"),
                ],
                Body::from(data),
            )
                .into_response()
        }
        Err(e) => {
            warn!(path = ?file_path, err = %e, "failed reading segment file");
            (StatusCode::INTERNAL_SERVER_ERROR, "Failed reading segment").into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use tower::ServiceExt;

    #[tokio::test]
    async fn test_serve_segment_lifecycle() {
        let temp_dir = tempfile::tempdir().unwrap();
        let stream_dir = temp_dir.path().join("s1");
        std::fs::create_dir_all(&stream_dir).unwrap();
        let file_path = stream_dir.join("seg_1.ts");
        std::fs::write(&file_path, b"dummy-ts-bytes").unwrap();

        let state = ReadServerState {
            recording_path: temp_dir.path().to_path_buf(),
            auth_token: "secret-token".into(),
        };
        let app = make_router(state);

        // 1. Unauthorized request
        let req_unauth = Request::builder()
            .uri("/segments/s1/seg_1.ts")
            .body(Body::empty())
            .unwrap();
        let res_unauth = app.clone().oneshot(req_unauth).await.unwrap();
        assert_eq!(res_unauth.status(), StatusCode::UNAUTHORIZED);

        // 2. Authorized request
        let req_auth = Request::builder()
            .uri("/segments/s1/seg_1.ts")
            .header(header::AUTHORIZATION, "Bearer secret-token")
            .body(Body::empty())
            .unwrap();
        let res_auth = app.clone().oneshot(req_auth).await.unwrap();
        assert_eq!(res_auth.status(), StatusCode::OK);

        // 3. Missing segment (returns 404 for R2 fallback)
        let req_missing = Request::builder()
            .uri("/segments/s1/nonexistent.ts")
            .header(header::AUTHORIZATION, "Bearer secret-token")
            .body(Body::empty())
            .unwrap();
        let res_missing = app.oneshot(req_missing).await.unwrap();
        assert_eq!(res_missing.status(), StatusCode::NOT_FOUND);
    }
}
