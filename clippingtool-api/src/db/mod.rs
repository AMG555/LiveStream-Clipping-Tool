//! Database connection and migration management.
//!
//! ## RLS session variables
//!
//! Every connection from the application pool MUST connect as the limited
//! `clippingtool_app` role (not superuser). The app sets two PostgreSQL
//! session-local variables on every connection checkout so that RLS policies
//! can scope queries to the correct tenant and user:
//!
//! ```sql
//! SET LOCAL app.current_org_id  = '<uuid>';
//! SET LOCAL app.current_user_id = '<uuid>';
//! ```
//!
//! These are set per-transaction via `set_rls_context()` before any
//! tenant-scoped query. If the variables are not set, RLS policies return
//! NULL from `app_current_org_id()` and no rows match — fail-closed.
//!
//! ## Connection role
//!
//! The `DATABASE_URL` must use `clippingtool_app`, never `postgres`.
//! Superuser connections bypass RLS entirely.

use anyhow::Result;
use sqlx::{postgres::PgPoolOptions, PgPool, Executor};
use tracing::info;
use uuid::Uuid;

/// Create the runtime PostgreSQL connection pool.
///
/// The pool connects as `clippingtool_app` (set in `DATABASE_URL`).
/// This role is subject to RLS — it cannot bypass policies.
/// Warns loudly if a superuser connection is detected.
pub async fn connect(database_url: &str) -> Result<PgPool> {
    info!("connecting to PostgreSQL (runtime pool)");

    let pool = PgPoolOptions::new()
        .max_connections(20)
        .after_connect(|conn, _meta| Box::pin(async move {
            let row: (bool,) = sqlx::query_as("SELECT usesuper FROM pg_user WHERE usename = current_user")
                .fetch_one(&mut *conn)
                .await
                .unwrap_or((false,));

            if row.0 {
                tracing::error!(
                    "DATABASE_URL connects as a PostgreSQL superuser — \
                     RLS is bypassed for all runtime queries. \
                     Set DATABASE_URL to 'clippingtool_app' in production."
                );
            }

            conn.execute("SET search_path = public").await?;
            Ok(())
        }))
        .connect(database_url)
        .await?;

    info!("PostgreSQL runtime pool established");
    Ok(pool)
}

/// Create the superuser PostgreSQL connection pool.
///
/// Used for:
///   1. Running SQLx migrations (require DDL privileges)
///   2. Auth bootstrap queries (user upsert before RLS context is set)
///
/// This pool BYPASSES RLS. Never use it for user-facing queries.
pub async fn connect_superuser(database_url: &str) -> Result<PgPool> {
    info!("connecting to PostgreSQL (superuser pool — migrations + auth bootstrap)");

    let pool = PgPoolOptions::new()
        .max_connections(5)   // Small pool — superuser is used minimally
        .after_connect(|conn, _meta| Box::pin(async move {
            conn.execute("SET search_path = public").await?;
            Ok(())
        }))
        .connect(database_url)
        .await?;

    info!("PostgreSQL superuser pool established");
    Ok(pool)
}

/// Run all pending SQLx migrations from the `migrations/` directory.
pub async fn migrate(pool: &PgPool) -> Result<()> {
    info!("running database migrations");
    // Migrations are run as the connected role — if using clippingtool_app,
    // grant ALTER TABLE / CREATE POLICY rights to a migration role instead,
    // or run migrations as postgres and restrict the app connection separately.
    sqlx::migrate!("./migrations").run(pool).await?;
    info!("migrations complete");
    Ok(())
}

/// Set the RLS session variables for the current transaction.
///
/// Must be called within a transaction before any tenant-scoped query.
/// Uses `SET LOCAL` so variables reset automatically when the transaction ends.
///
/// ```ignore
/// let mut tx = state.db.begin().await?;
/// db::set_rls_context(&mut *tx, org_id, user_id).await?;
/// // ... queries use RLS-scoped connection ...
/// tx.commit().await?;
/// ```
pub async fn set_rls_context(
    conn: impl sqlx::Executor<'_, Database = sqlx::Postgres>,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "SELECT set_config('app.current_org_id', $1::text, true),
                set_config('app.current_user_id', $2::text, true)"
    )
    .bind(org_id.to_string())
    .bind(user_id.to_string())
    .execute(conn)
    .await?;

    Ok(())
}

/// Clear RLS context — used when acting as a system/service account
/// that should not be scoped to any particular tenant.
///
/// NEVER call this on user-facing requests.
pub async fn clear_rls_context(
    conn: impl sqlx::Executor<'_, Database = sqlx::Postgres>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "SELECT set_config('app.current_org_id', '', true),
                set_config('app.current_user_id', '', true)"
    )
    .execute(conn)
    .await?;

    Ok(())
}
