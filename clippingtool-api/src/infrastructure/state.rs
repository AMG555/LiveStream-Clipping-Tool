//! Shared application state passed to all Axum handlers via `axum::Extension`.

use redis::Client as RedisClient;
use sqlx::PgPool;
use std::sync::Arc;

use crate::{
    auth::jwks::JwksCache,
    config::Config,
    events::EventBus,
    media_orchestrator::OrchestratorService,
};

// ── Superuser pool newtype ────────────────────────────────────────────────────

/// A newtype wrapper around a `PgPool` that connects as the superuser role
/// (bypasses Postgres RLS).
///
/// **Intentionally NOT `pub`-accessible as a plain `PgPool`.**
/// Callers must explicitly call `.pool()` to obtain the inner pool, which makes
/// every usage site a conscious, searchable decision rather than an accidental
/// `state.superuser_db` reference.
///
/// Permitted uses:
/// 1. DB migrations (startup only).
/// 2. Auth bootstrap — JIT upsert of users before RLS context is established.
/// 3. Background tasks that must query across all tenants (reconciler, metering, heartbeat).
///
/// **Forbidden uses:**
/// - Any handler that reads or writes user-owned data. Use `state.db` instead.
#[derive(Debug, Clone)]
pub struct SuperuserDb(PgPool);

impl SuperuserDb {
    /// Obtain the inner pool.
    ///
    /// **Read the doc comment on `SuperuserDb` before calling this.**
    /// Prefer `state.db` for all user-facing queries.
    pub fn pool(&self) -> &PgPool {
        &self.0
    }
}

// ── AppState ──────────────────────────────────────────────────────────────────

/// Application state shared across all request handlers.
///
/// Clone is cheap — all inner types are Arc-backed or Copy.
#[derive(Debug, Clone)]
pub struct AppState {
    pub config: Config,

    /// Runtime DB pool — connects as `clippingtool_app` (limited role, subject to RLS).
    /// Use for all user-facing queries.
    pub db: PgPool,

    /// Superuser DB pool — connects as `clippingtool` (superuser, bypasses RLS).
    ///
    /// Access via `.superuser_db.pool()`. The newtype forces every call site to be
    /// explicit — see [`SuperuserDb`] for permitted vs forbidden uses.
    pub superuser_db: SuperuserDb,

    pub redis: RedisClient,

    /// Supabase Auth JWKS cache — shared across all handlers for zero-cost JWT validation.
    /// DashMap inside: concurrent reads without lock contention.
    pub jwks_cache: JwksCache,

    /// Media orchestrator — placed streams, manages provider lifecycle.
    /// API handlers call `state.orchestrator.create_stream(...)` etc.
    pub orchestrator: OrchestratorService,

    /// Domain event bus — shared across all components.
    /// Handlers can publish events; background tasks subscribe and react.
    pub event_bus: Arc<EventBus>,
}

impl AppState {
    pub fn new(
        config:       Config,
        db:           PgPool,
        superuser_db: PgPool,
        redis:        RedisClient,
        jwks_cache:   JwksCache,
        orchestrator: OrchestratorService,
        event_bus:    Arc<EventBus>,
    ) -> Self {
        Self {
            config,
            db,
            superuser_db: SuperuserDb(superuser_db),
            redis,
            jwks_cache,
            orchestrator,
            event_bus,
        }
    }

    /// Obtain a Redis async multiplexed connection with exponential backoff retry.
    /// Resilient against transient Redis blips and failovers.
    pub async fn get_redis_conn_with_retry(&self) -> Result<redis::aio::MultiplexedConnection, anyhow::Error> {
        let mut retries = 4;
        let mut backoff = tokio::time::Duration::from_millis(50);
        loop {
            match self.redis.get_multiplexed_async_connection().await {
                Ok(conn) => return Ok(conn),
                Err(e) => {
                    retries -= 1;
                    if retries == 0 {
                        return Err(anyhow::anyhow!("Redis connection failed after retries: {}", e));
                    }
                    tracing::warn!(error = %e, ?backoff, "Redis connection failed, retrying...");
                    tokio::time::sleep(backoff).await;
                    backoff *= 2;
                }
            }
        }
    }

    /// Enqueue a job payload to a Redis list with automatic retry and exponential backoff.
    pub async fn enqueue_job_with_retry(&self, queue: &str, payload: &str) -> Result<(), anyhow::Error> {
        use redis::AsyncCommands;
        let mut retries = 4;
        let mut backoff = tokio::time::Duration::from_millis(50);
        loop {
            match self.redis.get_multiplexed_async_connection().await {
                Ok(mut conn) => {
                    match conn.lpush::<_, _, ()>(queue, payload).await {
                        Ok(_) => return Ok(()),
                        Err(e) => {
                            retries -= 1;
                            if retries == 0 {
                                return Err(anyhow::anyhow!("Redis LPUSH failed after retries: {}", e));
                            }
                            tracing::warn!(queue, error = %e, ?backoff, "Redis LPUSH failed, retrying...");
                            tokio::time::sleep(backoff).await;
                            backoff *= 2;
                        }
                    }
                }
                Err(e) => {
                    retries -= 1;
                    if retries == 0 {
                        return Err(anyhow::anyhow!("Redis connect failed for LPUSH: {}", e));
                    }
                    tracing::warn!(queue, error = %e, ?backoff, "Redis connect failed, retrying...");
                    tokio::time::sleep(backoff).await;
                    backoff *= 2;
                }
            }
        }
    }
}
