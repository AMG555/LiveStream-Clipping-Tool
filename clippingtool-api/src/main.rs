//! ClippingTool API — entry point.
//!
//! Startup sequence:
//! 1. Load config from environment
//! 2. Connect to PostgreSQL (runtime pool + superuser pool)
//! 3. Run pending migrations (superuser pool)
//! 4. Connect to Redis
//! 5. Initialize Supabase Auth JWKS cache
//! 6. Build EventBus + OrchestratorService
//! 7. Spawn background tasks:
//!    a. Reconciler (desired-state drift detection, 15s interval)
//!    b. Usage metering consumer (domain event → usage_events rows)
//!    c. Stream minute ticker (StreamMinuteTick every 60s per live stream)
//!    d. Queue snapshot task (queue_depth_snapshots every 60s, autoscaler signal)
//! 8. Build Axum router
//! 9. Start HTTP server

use std::net::SocketAddr;
use std::sync::Arc;
use tracing::info;

mod admin;
mod auth;
mod audit;
mod assets;
mod autoscaler;
mod dvr_archiver;
mod branding;
mod openapi;
mod clips;
mod config;
mod consent;
mod dashboard;
mod crypto;       // AES-256-GCM credential encryption
mod data_rights;
mod db;
mod destinations;
mod errors;
mod events;
mod infrastructure;
mod jobs;
mod media_node_provisioner;
mod media_nodes;
mod media_orchestrator;
mod metrics;
mod notifications;
mod organizations;
mod publishing;
mod queue_snapshot;
mod recordings;
mod roles;
mod streams;
mod usage_metering;
mod users;
mod validation;
mod workers;

mod dev;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // ── 1. Structured logging + optional OTel OTLP export ────────────────────
    //
    // OTel tracing is enabled when OTEL_EXPORTER_OTLP_ENDPOINT is set.
    // The env var must be a gRPC endpoint, e.g.:
    //   OTEL_EXPORTER_OTLP_ENDPOINT=http://otel-collector:4317
    //
    // If the variable is absent, the tracer is a no-op and the binary behaves
    // identically to before — zero overhead, no external dependency.
    init_tracing()?;

    // ── 2. Config ─────────────────────────────────────────────────────────────
    let cfg = config::Config::from_env()?;
    info!(
        version = env!("CARGO_PKG_VERSION"),
        env     = %cfg.rust_env,
        region  = %cfg.default_region,
        "starting clippingtool-api"
    );

    // ── 3. PostgreSQL — runtime pool (clippingtool_app, subject to RLS) ───────
    let db_pool = db::connect(&cfg.database_url).await?;

    // ── 4. PostgreSQL — superuser pool (bypasses RLS) ─────────────────────────
    // Used ONLY for: migrations, auth bootstrap, cross-tenant background tasks.
    let superuser_url = cfg.superuser_database_url
        .as_deref()
        .unwrap_or(cfg.database_url.as_str());

    if cfg.superuser_database_url.is_none() {
        tracing::warn!(
            "SUPERUSER_DATABASE_URL not set — using DATABASE_URL for superuser operations. \
             RLS bypass safety is reduced. Set SUPERUSER_DATABASE_URL in production."
        );
    }

    let superuser_pool = db::connect_superuser(superuser_url).await?;

    // ── 5. Migrations ─────────────────────────────────────────────────────────
    db::migrate(&superuser_pool).await?;

    // ── 6. Redis ──────────────────────────────────────────────────────────────
    let redis = redis::Client::open(cfg.redis_url.as_str())?;

    // ── 7. Supabase Auth JWKS ─────────────────────────────────────────────────
    // Fetches and caches the JWKS from the Supabase Auth endpoint at startup.
    // Controls env var: SUPABASE_AUTH_JWKS_URL (legacy: CLERK_JWKS_URL)
    let jwks_cache = auth::jwks::JwksCache::new(cfg.clerk_jwks_url.clone());
    if cfg.clerk_dev_bypass {
        tracing::warn!("AUTH_DEV_BYPASS=true — skipping JWKS fetch (dev mode only)");
    } else {
        jwks_cache.initialize().await?;
    }

    // ── 8. Event bus ──────────────────────────────────────────────────────────
    let event_bus = events::new_event_bus(cfg.event_bus_capacity);

    // ── 9. Orchestrator service ───────────────────────────────────────────────
    // Uses the *runtime* pool for stream updates (RLS-scoped per request).
    // The reconciler uses the superuser pool for cross-tenant queries.
    let orchestrator = {
        // Pass the node API token so outbound MediaMTX API calls carry auth.
        // None when NODE_API_TOKEN is unset (dev mode — MediaMTX runs without auth).
        let node_api_token = if cfg.node_api_token.is_empty() {
            None
        } else {
            Some(cfg.node_api_token.clone())
        };
        let base = media_orchestrator::OrchestratorService::new(
            db_pool.clone(),
            Arc::clone(&event_bus),
            node_api_token,
        );
        // Attach media node auto-provisioner when enabled.
        // provision_and_wait() uses the superuser pool so it can poll across all
        // tenants while waiting for the new node to register.
        match media_node_provisioner::MediaNodeProvisioner::from_config(
            &cfg,
            superuser_pool.clone(),
        ) {
            Some(provisioner) => {
                info!(
                    region   = %cfg.media_node_vultr_region,
                    plan     = %cfg.media_node_vultr_plan,
                    capacity = cfg.media_node_capacity,
                    "media_node_provisioner: enabled"
                );
                base.with_provisioner(provisioner)
            }
            None => {
                info!("media_node_provisioner: disabled (MEDIA_NODE_PROVISION_ENABLED not set)");
                base
            }
        }
    };

    // ── 10. Background tasks ──────────────────────────────────────────────────

    // a. Reconciler: desired-state drift detection (superuser pool, cross-tenant)
    {
        let node_api_token_r = if cfg.node_api_token.is_empty() {
            None
        } else {
            Some(cfg.node_api_token.clone())
        };
        let reconciler = media_orchestrator::reconciliation::reconciler::Reconciler::new(
            superuser_pool.clone(),
            Arc::clone(&event_bus),
            node_api_token_r,
        );
        let _handle = reconciler.spawn();
        info!("reconciler: spawned");
    }

    // b. Usage metering consumer
    {
        let usage_rx = event_bus.subscribe();
        let metering = usage_metering::UsageMeteringService::new(
            superuser_pool.clone(),
            usage_rx,
        );
        let _handle = metering.spawn();
        info!("usage_metering: spawned");
    }

    // c. Stream minute ticker (emits StreamMinuteTick every 60s for billing)
    {
        let ticker = usage_metering::StreamMinuteTicker::new(
            superuser_pool.clone(),
            Arc::clone(&event_bus),
        );
        let _handle = ticker.spawn();
        info!("stream_minute_ticker: spawned");
    }

    // d. Queue depth snapshot task (writes to queue_depth_snapshots every 60s)
    {
        let snapshot_task = queue_snapshot::QueueSnapshotTask::new(
            superuser_pool.clone(),
            redis.clone(),
        );
        let _handle = snapshot_task.spawn();
        info!("queue_snapshot: spawned");
    }

    // e. Heartbeat staleness monitor (marks stale nodes offline, degrades affected streams)
    {
        let monitor = media_orchestrator::reconciliation::heartbeat_monitor::HeartbeatMonitor::new(
            superuser_pool.clone(),
            Arc::clone(&event_bus),
        );
        let _handle = monitor.spawn();
        info!("heartbeat_monitor: spawned");
    }

    // f. Autoscaler: queue-driven dynamic burst VM lifecycle (Phase 2)
    if let Some(autoscaler_svc) = autoscaler::AutoscalerService::from_env(redis.clone()) {
        let _handle = autoscaler_svc.spawn();
        info!("autoscaler: spawned");
    }

    // h. DVR archival daemon — uploads .ts segments to R2, then deletes local copies.
    // Enabled when DVR_ARCHIVAL_ENABLED=true. Only meaningful on media nodes where
    // MediaMTX writes recordings to /recordings (or DVR_RECORDINGS_DIR).
    if let Some(archiver) = dvr_archiver::DvrArchiver::from_config(&cfg).await {
        let _handle = archiver.spawn();
        info!("dvr_archiver: spawned");
    }

    // g. Dev Media Node Heartbeat (keeps local mediamtx node alive in dev mode)
    if cfg.clerk_dev_bypass {
        let dev_pool = superuser_pool.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
            loop {
                interval.tick().await;
                let _ = sqlx::query(
                    r#"
                    INSERT INTO media_nodes (
                        name, hostname, region, state, capacity_streams,
                        provider, api_base_url, rtmp_port, hls_port, srt_port,
                        last_heartbeat_at, registered_at, updated_at
                    ) VALUES (
                        'mediamtx-local-01', 'localhost', 'local', 'active', 50,
                        'mediamtx', 'http://mediamtx:9997', 1935, 8888, 8890,
                        NOW(), NOW(), NOW()
                    )
                    ON CONFLICT (name) DO UPDATE SET
                        state = 'active',
                        last_heartbeat_at = NOW(),
                        updated_at = NOW()
                    "#
                )
                .execute(&dev_pool)
                .await;
            }
        });
        info!("dev_media_node_heartbeat: spawned");
    }

    // ── 11. Build app state ───────────────────────────────────────────────────
    let state = infrastructure::AppState::new(
        cfg.clone(),
        db_pool,
        superuser_pool,
        redis,
        jwks_cache,
        orchestrator,
        event_bus,
    );

    // ── 12. Axum router ───────────────────────────────────────────────────────
    let app = infrastructure::router::build(state);

    // ── 13. Start server ──────────────────────────────────────────────────────
    let addr: SocketAddr = format!("{}:{}", cfg.server_host, cfg.server_port).parse()?;
    info!(%addr, "listening");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;

    Ok(())
}

// ── Tracing initialisation ───────────────────────────────────────────────────

/// Initialise structured JSON logging.
///
/// If `OTEL_EXPORTER_OTLP_ENDPOINT` is set, an OTLP gRPC exporter is also
/// attached so that distributed traces flow to the configured collector
/// (Grafana Tempo, Honeycomb, Jaeger, etc.).
///
/// Without the env var this is a pure JSON stdout logger — identical behaviour
/// to the previous implementation, zero additional overhead.
fn init_tracing() -> anyhow::Result<()> {
    use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info"));

    let fmt_layer = tracing_subscriber::fmt::layer().json();

    match std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT") {
        Ok(endpoint) => {
            use opentelemetry_otlp::WithExportConfig;
            use opentelemetry_sdk::{runtime, trace as sdktrace};

            let tracer = opentelemetry_otlp::new_pipeline()
                .tracing()
                .with_exporter(
                    opentelemetry_otlp::new_exporter()
                        .tonic()
                        .with_endpoint(&endpoint),
                )
                .with_trace_config(
                    sdktrace::config().with_resource(opentelemetry_sdk::Resource::new(vec![
                        opentelemetry::KeyValue::new(
                            "service.name",
                            std::env::var("OTEL_SERVICE_NAME")
                                .unwrap_or_else(|_| "clippingtool-api".to_string()),
                        ),
                        opentelemetry::KeyValue::new(
                            "service.version",
                            env!("CARGO_PKG_VERSION"),
                        ),
                    ])),
                )
                .install_batch(runtime::Tokio)
                .map_err(|e| anyhow::anyhow!("OTel OTLP init failed: {}", e))?;

            let otel_layer = tracing_opentelemetry::layer().with_tracer(tracer);

            tracing_subscriber::registry()
                .with(env_filter)
                .with(fmt_layer)
                .with(otel_layer)
                .init();

            tracing::info!(
                endpoint = %endpoint,
                "OTel OTLP tracing enabled"
            );
        }
        Err(_) => {
            // No OTLP endpoint configured — pure JSON stdout only.
            tracing_subscriber::registry()
                .with(env_filter)
                .with(fmt_layer)
                .init();
        }
    }

    Ok(())
}
