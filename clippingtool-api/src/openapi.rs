//! OpenAPI 3.1 specification for the ClippingTool API.
//!
//! Generated at startup via `utoipa`. The spec is served at:
//!   GET /openapi.json  — machine-readable spec (used by SDKs, Postman, etc.)
//!   GET /docs          — Swagger UI (dev only; gated behind AUTH_DEV_BYPASS)
//!
//! # Adding a new endpoint
//!
//! 1. Annotate the handler with `#[utoipa::path(...)]`.
//! 2. Add the handler function to the `paths(...)` list in `ApiDoc` below.
//! 3. Add any new request/response types to the `components(schemas(...))` list.
//!
//! # Design
//!
//! We annotate the key public + internal paths. Worker and node internal
//! endpoints are documented for completeness but marked as internal in their
//! operation summaries.

use utoipa::{openapi::security::{Http, HttpAuthScheme, SecurityScheme}, Modify, OpenApi};

// ── Schema types ──────────────────────────────────────────────────────────────
// Inline schema definitions for request/response bodies used across endpoints.

/// Paginated list response envelope (cursor-based).
#[derive(utoipa::ToSchema)]
#[allow(dead_code)]
pub struct PageEnvelope {
    /// Items on this page.
    data: Vec<serde_json::Value>,
    /// Maximum items per page requested.
    limit: i64,
    /// True when more pages exist.
    has_more: bool,
    /// ISO 8601 timestamp to pass as `cursor` to fetch the next page.
    /// Null on the last page.
    next_cursor: Option<chrono::DateTime<chrono::Utc>>,
}

/// Standard error response.
#[derive(utoipa::ToSchema, serde::Serialize)]
#[allow(dead_code)]
pub struct ErrorBody {
    error: ErrorDetail,
}

#[derive(utoipa::ToSchema, serde::Serialize)]
#[allow(dead_code)]
pub struct ErrorDetail {
    /// Machine-readable error code, e.g. "NOT_FOUND", "VALIDATION_ERROR".
    code:    String,
    /// Human-readable description.
    message: String,
}

/// Health check response.
#[derive(utoipa::ToSchema, serde::Serialize)]
#[allow(dead_code)]
pub struct HealthResponse {
    status:  String,
    version: String,
}

// ── Security scheme ───────────────────────────────────────────────────────────
// All protected endpoints use Supabase Auth bearer JWTs.
// Worker/node endpoints use their own bearer tokens (documented inline).

// ── OpenAPI document ──────────────────────────────────────────────────────────

/// The root OpenAPI document.
///
/// Paths are annotated on handler functions in their respective modules via
/// `#[utoipa::path(...)]`. Only the most important paths are fully annotated;
/// the remaining are stubs that can be filled in incrementally.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "ClippingTool API",
        version = "0.1.0",
        description = "Control plane API for the ClippingTool live-video clipping platform.\n\n\
            Authentication: pass a Supabase Auth JWT as `Authorization: Bearer <token>`.\n\
            Worker/node internal endpoints use their own bearer tokens (see endpoint docs).\n\n\
            Pagination: list endpoints use **cursor-based pagination**. On the first page, \
            omit `cursor`. The response includes `next_cursor` — pass it as `cursor` to \
            fetch the next page. `next_cursor` is `null` on the last page.",
        contact(name = "ClippingTool Engineering", email = "engineering@clippingtool.com"),
        license(name = "UNLICENSED"),
    ),
    servers(
        (url = "https://api.clippingtool.com", description = "Production"),
        (url = "http://localhost:8080",         description = "Local development"),
    ),
    modifiers(&SecurityAddon),
    components(
        schemas(
            PageEnvelope,
            ErrorBody,
            ErrorDetail,
            HealthResponse,
        ),
    ),
    paths(
        // ── Health ────────────────────────────────────────────────────────────
        health,

        // ── Auth & Users ──────────────────────────────────────────────────────
        get_me,
        update_me,

        // ── Organizations ──────────────────────────────────────────────────────
        list_organizations,
        create_organization,
        get_organization,
        update_organization,
        delete_organization,

        // ── Streams ───────────────────────────────────────────────────────────
        list_streams,
        create_stream,
        get_stream,
        update_stream,
        delete_stream,
        start_stream,
        stop_stream,
        rotate_stream_key,

        // ── Clips ─────────────────────────────────────────────────────────────
        list_clips,
        create_clip_range,
        create_clip_last_n,
        get_clip,
        update_clip,
        delete_clip,
        download_clip,
        export_clip,
        create_marker,
        list_markers,
        stop_marker,

        // ── Destinations ──────────────────────────────────────────────────────
        list_destinations,
        create_destination,
        get_destination,
        update_destination,
        delete_destination,

        // ── Media Nodes (admin) ───────────────────────────────────────────────
        list_media_nodes,
        get_media_node,

        // ── Metrics ───────────────────────────────────────────────────────────
        get_queue_metrics,
        get_node_metrics,
        get_worker_metrics,

        // ── Workers (internal) ───────────────────────────────────────────────
        register_worker,
        worker_heartbeat,

        // ── Media Nodes (internal) ────────────────────────────────────────────
        register_media_node,
        media_node_heartbeat,
    ),
    tags(
        (name = "health",        description = "Health check"),
        (name = "auth",          description = "Authentication and user profile"),
        (name = "organizations", description = "Organization management"),
        (name = "streams",       description = "Live stream channels"),
        (name = "clips",         description = "DVR clip creation and management"),
        (name = "destinations",  description = "RTMP push destinations"),
        (name = "media-nodes",   description = "Media node admin and status"),
        (name = "metrics",       description = "Infrastructure observability metrics"),
        (name = "workers",       description = "FFmpeg worker registration (internal)"),
    ),
)]
pub struct ApiDoc;

/// Adds bearer JWT and worker token security schemes to the OpenAPI document.
struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "bearer_jwt",
            SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
        );
        components.add_security_scheme(
            "worker_token",
            SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
        );
    }
}

// ── Path stubs ────────────────────────────────────────────────────────────────
// Each stub is a no-op function carrying a #[utoipa::path] annotation.
// The HTTP method keyword is hardcoded on each function — utoipa v4's proc-macro
// cannot accept a macro-metavar for the method position.
// The real handler implementations live in their respective handler modules.

// Health
#[utoipa::path(get, path = "/health", tag = "health",
    responses((status = 200, description = "Success"), (status = 500, description = "Internal error", body = ErrorBody)))]
#[allow(dead_code)] fn health() {}

// Auth
#[utoipa::path(get, path = "/v1/auth/me", tag = "auth",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn get_me() {}

#[utoipa::path(patch, path = "/v1/users/me", tag = "auth",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn update_me() {}

// Organizations
#[utoipa::path(get, path = "/v1/organizations", tag = "organizations",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn list_organizations() {}

#[utoipa::path(post, path = "/v1/organizations", tag = "organizations",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn create_organization() {}

#[utoipa::path(get, path = "/v1/organizations/{id}", tag = "organizations",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn get_organization() {}

#[utoipa::path(patch, path = "/v1/organizations/{id}", tag = "organizations",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn update_organization() {}

#[utoipa::path(delete, path = "/v1/organizations/{id}", tag = "organizations",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 403, description = "Forbidden", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn delete_organization() {}

// Streams
#[utoipa::path(get, path = "/v1/streams", tag = "streams",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn list_streams() {}

#[utoipa::path(post, path = "/v1/streams", tag = "streams",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn create_stream() {}

#[utoipa::path(get, path = "/v1/streams/{id}", tag = "streams",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn get_stream() {}

#[utoipa::path(patch, path = "/v1/streams/{id}", tag = "streams",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn update_stream() {}

#[utoipa::path(delete, path = "/v1/streams/{id}", tag = "streams",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn delete_stream() {}

#[utoipa::path(post, path = "/v1/streams/{id}/start", tag = "streams",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn start_stream() {}

#[utoipa::path(post, path = "/v1/streams/{id}/stop", tag = "streams",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn stop_stream() {}

#[utoipa::path(post, path = "/v1/streams/{id}/rotate-key", tag = "streams",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn rotate_stream_key() {}

// Clips
#[utoipa::path(get, path = "/v1/clips", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn list_clips() {}

#[utoipa::path(post, path = "/v1/clips", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn create_clip_range() {}

#[utoipa::path(post, path = "/v1/clips/last-n", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn create_clip_last_n() {}

#[utoipa::path(post, path = "/v1/clips/markers", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn create_marker() {}

#[utoipa::path(get, path = "/v1/clips/markers", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn list_markers() {}

#[utoipa::path(post, path = "/v1/clips/markers/{id}/stop", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn stop_marker() {}

#[utoipa::path(get, path = "/v1/clips/{id}", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn get_clip() {}

#[utoipa::path(patch, path = "/v1/clips/{id}", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn update_clip() {}

#[utoipa::path(delete, path = "/v1/clips/{id}", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn delete_clip() {}

#[utoipa::path(get, path = "/v1/clips/{id}/download", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn download_clip() {}

#[utoipa::path(post, path = "/v1/clips/{id}/export", tag = "clips",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn export_clip() {}

// Destinations
#[utoipa::path(get, path = "/v1/destinations", tag = "destinations",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn list_destinations() {}

#[utoipa::path(post, path = "/v1/destinations", tag = "destinations",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn create_destination() {}

#[utoipa::path(get, path = "/v1/destinations/{id}", tag = "destinations",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn get_destination() {}

#[utoipa::path(patch, path = "/v1/destinations/{id}", tag = "destinations",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 422, description = "Validation error", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn update_destination() {}

#[utoipa::path(delete, path = "/v1/destinations/{id}", tag = "destinations",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn delete_destination() {}

// Media nodes (admin)
#[utoipa::path(get, path = "/v1/media-nodes", tag = "media-nodes",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn list_media_nodes() {}

#[utoipa::path(get, path = "/v1/media-nodes/{id}", tag = "media-nodes",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 404, description = "Not found", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn get_media_node() {}

// Metrics
#[utoipa::path(get, path = "/v1/metrics/queues", tag = "metrics",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn get_queue_metrics() {}

#[utoipa::path(get, path = "/v1/metrics/nodes", tag = "metrics",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn get_node_metrics() {}

#[utoipa::path(get, path = "/v1/metrics/workers", tag = "metrics",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("bearer_jwt" = [])))]
#[allow(dead_code)] fn get_worker_metrics() {}

// Internal — workers
#[utoipa::path(post, path = "/v1/workers/register", tag = "workers",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("worker_token" = [])))]
#[allow(dead_code)] fn register_worker() {}

#[utoipa::path(post, path = "/v1/workers/{id}/heartbeat", tag = "workers",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("worker_token" = [])))]
#[allow(dead_code)] fn worker_heartbeat() {}

// Internal — media nodes
#[utoipa::path(post, path = "/v1/media-nodes-internal/register", tag = "media-nodes",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("node_token" = [])))]
#[allow(dead_code)] fn register_media_node() {}

#[utoipa::path(post, path = "/v1/media-nodes-internal/{id}/heartbeat", tag = "media-nodes",
    responses((status = 200, description = "Success"), (status = 401, description = "Unauthorized", body = ErrorBody), (status = 500, description = "Internal error", body = ErrorBody)),
    security(("node_token" = [])))]
#[allow(dead_code)] fn media_node_heartbeat() {}
