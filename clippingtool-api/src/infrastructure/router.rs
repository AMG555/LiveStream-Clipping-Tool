//! Axum router: mounts all domain routes under their respective prefixes.

use axum::{http::HeaderValue, middleware, routing::{get, post}, Router};
use axum_prometheus::PrometheusMetricLayer;
use tower_http::{
    cors::{AllowHeaders, AllowMethods, CorsLayer},
    request_id::{MakeRequestUuid, SetRequestIdLayer},
    timeout::TimeoutLayer,
    trace::TraceLayer,
};
use std::time::Duration;
use utoipa::OpenApi as _;
use utoipa_swagger_ui::SwaggerUi;

use crate::{
    auth::{middleware::auth_middleware, webhook::handle_clerk_webhook},
    infrastructure::{
        security_headers::security_headers_middleware,
        AppState,
    },
};

/// Build the full application router with all middleware and domain routes.
///
/// Route structure:
/// ```text
/// GET  /health                                  — public health check
/// POST /v1/webhooks/clerk                       — legacy tombstone (410 Gone)
///
/// GET  /v1/auth/me                              — authenticated: current user profile
/// PATCH /v1/users/me                            — update own profile (display_name)
///
/// /v1/organizations/*                           — org CRUD
/// /v1/streams/*                                 — stream/channel CRUD
///   POST /v1/streams/:id/start                  —   set desired_state = live
///   POST /v1/streams/:id/stop                   —   set desired_state = stopped
/// GET  /v1/dashboard/stats                       — aggregated live stats (live channels, clips today, storage, jobs)
///
/// /v1/clips/*                                   — clip CRUD + Redis enqueue
///   POST /v1/clips                              —   Mode 1: create clip from wall-clock range
///   POST /v1/clips/last-n                       —   Mode 2: clip last N seconds from live edge
///   POST /v1/clips/markers                      —   Mode 3: mark in-point (live stream)
///   GET  /v1/clips/markers                      —   list open/recent markers for org
///   POST /v1/clips/markers/:id/stop             —   Mode 4: mark out-point → create clip
///   POST /v1/clips/:id/export                   —   Mode 5: re-queue transcode with transforms
/// /v1/assets/*                                  — asset upload / list
/// /v1/destinations/*                            — destination CRUD
/// /v1/publishing/*                              — publishing jobs
/// /v1/recordings/*                              — recording segments
///   POST /v1/recordings/segments                —   node agent: report new .ts segment
///   POST /v1/recordings/segments/:id/archived  —   sync script: mark segment on R2
/// /v1/media-nodes/*                             — media node health + admin
/// /v1/workers/*                                 — FFmpeg worker registration + heartbeat
///   POST /v1/workers/register                   —   worker startup registration
///   POST /v1/workers/:id/heartbeat              —   15s worker heartbeat
///   GET  /v1/workers/pool/:pool_type            —   pool-level load summary
/// /v1/metrics/*                                 — infrastructure observability
///   GET  /v1/metrics/queues                     —   queue depth snapshots (autoscaler signal)
///   GET  /v1/metrics/nodes                      —   media node load summary
///   GET  /v1/metrics/workers                    —   worker pool utilization
/// /v1/jobs/*                                    — async job status
/// /v1/notifications/*                           — SSE notification stream
/// /v1/consent/*                                 — DPDP consent
/// /v1/data-rights-requests/*                    — DPDP data rights
/// ```
pub fn build(state: AppState) -> Router {
    // ── Prometheus metrics layer ──────────────────────────────────────────────
    // Exposes GET /metrics in Prometheus text format.
    // Mounted outside auth middleware — Prometheus scrapers don't carry JWTs.
    // Access should be restricted at the network/firewall level in production
    // (e.g. only allow your Prometheus server's IP to reach /metrics).
    let (prometheus_layer, metrics_handle) = PrometheusMetricLayer::pair();

    // ── OpenAPI spec ──────────────────────────────────────────────────────────
    // GET /openapi.json — machine-readable spec. Public (no auth required).
    // GET /docs         — Swagger UI (public; restrict at network level in prod).
    let openapi_spec = crate::openapi::ApiDoc::openapi();
    let openapi_json = serde_json::to_string_pretty(&openapi_spec)
        .unwrap_or_else(|_| "{}".to_string());

    // ── Public routes (no auth) ───────────────────────────────────────────────
    let mut public_routes = Router::new()
        .route("/health", axum::routing::get(health_handler))
        .route("/metrics", get(move || async move {
            // axum-prometheus HTTP metrics (request counts, latency histograms)
            let mut output = metrics_handle.render();
            // Append DVR archiver gauges (last_upload_ts, archived_total, cb_open).
            // Written by DvrArchiver background task via global atomics.
            output.push_str(&crate::dvr_archiver::metrics::render_dvr_metrics());
            output
        }))
        // OpenAPI spec — served as JSON for SDK generation and tooling.
        .route("/openapi.json", get(move || {
            let json = openapi_json.clone();
            async move {
                axum::response::Response::builder()
                    .header("Content-Type", "application/json")
                    .body(axum::body::Body::from(json))
                    .unwrap()
            }
        }))
        // Legacy Clerk webhook tombstone — returns 410 Gone.
        // User sync is now handled by Postgres trigger (migration 011 / ADR-016).
        // Keep this route until all external webhook configurations are decommissioned.
        .route("/v1/webhooks/clerk", post(handle_clerk_webhook));

    // Development-only routes — ONLY mounted when AUTH_DEV_BYPASS=true.
    // These endpoints bypass authentication entirely and must never be reachable
    // in production. Gating on the runtime flag (not just a compile-time feature)
    // because the same binary may run in staging with the flag off.
    if state.config.clerk_dev_bypass {
        public_routes = public_routes
            .route(
                "/v1/dev/bootstrap-local-test",
                post(crate::dev::handlers::bootstrap_local_test),
            )
            .route(
                "/v1/dev/mock-storage/*key",
                axum::routing::get(crate::dev::handlers::serve_mock_storage),
            )
            // Swagger UI — dev only. Browse the API at http://localhost:8080/docs
            // Not mounted in production — operators use the /openapi.json spec directly.
            // Use /swagger-spec.json as the internal SwaggerUi route to avoid
            // colliding with the public /openapi.json handler registered above.
            .merge(
                SwaggerUi::new("/docs")
                    .url("/swagger-spec.json", crate::openapi::ApiDoc::openapi()),
            );
    }

    // ── Internal routes (node/worker-to-API, validated by their own bearer tokens)
    // These do NOT use the Supabase JWT middleware — they validate their own tokens.
    let internal_routes = Router::new()
        .nest("/v1/internal/publishing",  crate::publishing::handlers::internal_router())
        .nest("/v1/internal/clips",       crate::clips::handlers::internal_router())
        // Worker routes: heartbeat/register use WORKER_API_TOKEN, not Supabase JWT
        .nest("/v1/workers",              crate::workers::handlers::router())
        // Media node internal routes: register + heartbeat use NODE_API_TOKEN
        // They are mounted at /v1/media-nodes-internal (outside Supabase JWT) so the node agent
        // does not need a user session. GET /v1/media-nodes/* (admin reads) stays in protected.
        .nest("/v1/media-nodes-internal", crate::media_nodes::handlers::internal_router())
        .nest("/v1/recordings-internal",  crate::recordings::handlers::internal_router())
        .nest("/v1/recordings",           crate::recordings::handlers::internal_router());

    // ── Protected routes (require valid Supabase Auth JWT) ───────────────────
    let protected_routes = Router::new()
        // ── Auth & users ────────────────────────────────────────────────────
        .nest("/v1/admin",     crate::admin::handlers::router())
        .nest("/v1/auth",      crate::auth::handlers::router())
        .nest("/v1/users",     crate::users::handlers::router())

        // ── Dashboard aggregates ─────────────────────────────────────────────
        .nest("/v1/dashboard", crate::dashboard::handlers::router())

        // ── Audit log ────────────────────────────────────────────────────────
        .nest("/v1/audit",     crate::audit::handlers::router())

        // ── Core domain routes ───────────────────────────────────────────────
        .nest("/v1/organizations",        crate::organizations::handlers::router())
        .nest("/v1/streams",              crate::streams::handlers::router())
        .nest("/v1/clips",                crate::clips::handlers::router())
        .nest("/v1/assets",               crate::assets::handlers::router())
        .nest("/v1/destinations",         crate::destinations::handlers::router())
        .nest("/v1/publishing",           crate::publishing::handlers::router())
        .nest("/v1/recordings",           crate::recordings::handlers::router())

        // ── Infrastructure / operational routes ──────────────────────────────
        .nest("/v1/media-nodes",          crate::media_nodes::handlers::router())
        .nest("/v1/metrics",              crate::metrics::handlers::router())
        .nest("/v1/jobs",                 crate::jobs::handlers::router())
        .nest("/v1/notifications",        crate::notifications::handlers::router())

        // ── Compliance routes (DPDP) ─────────────────────────────────────────
        .nest("/v1/consent",              crate::consent::handlers::router())
        .nest("/v1/data-rights-requests", crate::data_rights::handlers::router())

        // Apply Supabase Auth JWT validation to ALL protected routes
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ));

    // ── Assemble and apply shared middleware ──────────────────────────────────
    public_routes
        .merge(internal_routes)
        .merge(protected_routes)
        .layer(
            tower::ServiceBuilder::new()
                // Security headers on every response — outermost layer
                .layer(middleware::from_fn(security_headers_middleware))
                .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
                .layer(TraceLayer::new_for_http())
                // Prometheus metrics — counts requests and records latency histograms.
                // Must be placed AFTER TraceLayer so it sees final status codes.
                .layer(prometheus_layer)
                .layer(TimeoutLayer::new(Duration::from_secs(30)))
                .layer(build_cors_layer(&state.config.allowed_origins, state.config.is_production())),
        )
        .with_state(state)
}

/// Build a production-safe CORS layer.
///
/// - In production: only origins in `ALLOWED_ORIGINS` are permitted,
///   credentials are allowed, and no wildcard is ever used.
/// - In development: same allowlist applies (defaults to localhost origins via config).
///
/// `allow_origin(Any)` is NEVER used — that would allow any website to make
/// credentialed requests to the API, which is a CSRF / data-exfiltration risk.
fn build_cors_layer(allowed_origins: &[String], _is_production: bool) -> CorsLayer {
    let origins: Vec<HeaderValue> = allowed_origins
        .iter()
        .filter_map(|origin| {
            match origin.parse::<HeaderValue>() {
                Ok(v) => Some(v),
                Err(_) => {
                    tracing::warn!(origin = %origin, "ALLOWED_ORIGINS contains an unparseable value — skipping");
                    None
                }
            }
        })
        .collect();

    if origins.is_empty() {
        // If misconfigured, default to refusing all cross-origin requests rather
        // than opening up. This is fail-closed behaviour.
        tracing::error!("ALLOWED_ORIGINS produced zero valid origins — CORS will block all cross-origin requests");
    }

    CorsLayer::new()
        .allow_origin(origins)
        .allow_methods(AllowMethods::list([
            axum::http::Method::GET,
            axum::http::Method::POST,
            axum::http::Method::PATCH,
            axum::http::Method::DELETE,
            axum::http::Method::OPTIONS,
        ]))
        .allow_headers(AllowHeaders::list([
            axum::http::header::AUTHORIZATION,
            axum::http::header::CONTENT_TYPE,
            axum::http::header::ACCEPT,
            // x-request-id — clients may send this for tracing correlation
            "x-request-id".parse().expect("valid header name"),
        ]))
        .allow_credentials(true)
}

/// GET /health
/// Public health check. Returns 200 with version when the API is ready.
async fn health_handler() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}
