//! Queue depth snapshot background task.
//!
//! Every 60 seconds, this task:
//!   1. Queries Redis for the length of each named queue.
//!   2. Queries PostgreSQL for the age of the oldest pending job per pool.
//!   3. Queries `worker_pool_members` for the active worker count per pool.
//!   4. Inserts a row into `queue_depth_snapshots`.
//!
//! These snapshots are the signal source for external autoscalers.
//! They are also surfaced via GET /v1/metrics/queues.
//!
//! # Why not a Prometheus counter?
//! Prometheus scrape is pull-based and needs a running scraper.
//! The DB snapshots work without Prometheus — autoscaler scripts can poll
//! the REST endpoint directly. Prometheus can scrape the endpoint too.

use anyhow::Result;
use redis::AsyncCommands;
use sqlx::PgPool;
use std::collections::HashMap;
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

// Pool → list of queue names it consumes.
// MUST mirror WorkerPoolType::queues() in clippingtool-worker/src/config.rs exactly.
// WorkerPoolType::Export consumes [CLIP_TRANSCODE, CLIP_COPY_LOW] — not clip-copy-high.
static POOL_QUEUES: &[(&str, &[&str])] = &[
    ("copy",        &["ct:queue:clip-copy-high", "ct:queue:clip-copy-normal", "ct:queue:clip-copy-low"]),
    ("cpu",         &["ct:queue:clip-transcode"]),
    ("heavy",       &["ct:queue:clip-transcode-heavy"]),
    ("thumbnail",   &["ct:queue:thumbnail"]),
    ("subtitle",    &["ct:queue:caption", "ct:queue:transcription"]),
    ("ai",          &["ct:queue:ai-analysis"]),
    // export pool: transcode-first, then low-priority copy (long-form exports)
    ("export",      &["ct:queue:clip-transcode", "ct:queue:clip-copy-low"]),
    // publishing pool: RTMP push of finished clips to destinations
    ("publishing",  &["ct:queue:publishing"]),
];

pub struct QueueSnapshotTask {
    db:    PgPool,
    redis: redis::Client,
}

impl QueueSnapshotTask {
    pub fn new(db: PgPool, redis: redis::Client) -> Self {
        Self { db, redis }
    }

    /// Spawn the background task. Returns a JoinHandle — store it to keep the task alive.
    pub fn spawn(self) -> JoinHandle<()> {
        tokio::spawn(async move {
            self.run().await;
        })
    }

    async fn run(&self) {
        let mut interval = tokio::time::interval(
            tokio::time::Duration::from_secs(60)
        );
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        info!("queue_snapshot: task started (60s interval)");

        loop {
            interval.tick().await;

            if let Err(e) = self.take_snapshot().await {
                warn!(error = %e, "queue_snapshot: failed to take snapshot");
            }
        }
    }

    async fn take_snapshot(&self) -> Result<()> {
        let mut conn = self.redis.get_async_connection().await?;

        // Build a map: pool → (total_depth, primary_queue_name)
        let mut pool_depths: HashMap<&str, (i64, &str)> = HashMap::new();

        for &(pool, queues) in POOL_QUEUES {
            let mut total_depth: i64 = 0;
            let primary_queue = queues.first().copied().unwrap_or("unknown");

            for &queue_name in queues {
                let depth: i64 = conn.llen(queue_name).await.unwrap_or(0);
                total_depth += depth;
            }

            pool_depths.insert(pool, (total_depth, primary_queue));
        }

        // For each pool: get active worker count + oldest pending job age from DB
        for &(pool, _) in POOL_QUEUES {
            let (depth, primary_queue) = pool_depths[pool];

            // Active worker count (ready or busy, not draining/offline)
            let active_workers: i64 = sqlx::query_scalar!(
                r#"
                SELECT COUNT(*)
                FROM   worker_pool_members
                WHERE  worker_pool = $1
                  AND  state IN ('ready', 'busy')
                "#,
                pool,
            )
            .fetch_one(&self.db)
            .await
            .unwrap_or(Some(0))
            .unwrap_or(0);

            // Oldest pending job age in seconds for this pool
            let oldest_age_secs: Option<i32> = sqlx::query_scalar!(
                r#"
                SELECT EXTRACT(EPOCH FROM (NOW() - MIN(enqueued_at)))::INTEGER
                FROM   processing_jobs
                WHERE  worker_pool_type = $1
                  AND  status = 'pending'
                "#,
                pool,
            )
            .fetch_one(&self.db)
            .await
            .unwrap_or(None);

            // Insert snapshot
            sqlx::query!(
                r#"
                INSERT INTO queue_depth_snapshots
                    (queue_name, worker_pool, depth,
                     oldest_job_age_secs, active_workers, recorded_at)
                VALUES ($1, $2, $3, $4, $5, NOW())
                "#,
                primary_queue,
                pool,
                depth as i32,
                oldest_age_secs,
                active_workers as i32,
            )
            .execute(&self.db)
            .await
            .map_err(|e| {
                error!(pool = %pool, error = %e, "queue_snapshot: DB insert failed");
                e
            })?;
        }

        Ok(())
    }
}
