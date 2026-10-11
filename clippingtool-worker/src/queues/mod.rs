//! Queue consumer: BLPOP-based Redis queue worker with semaphore-bounded concurrency.
//!
//! # Design
//! - One consumer task per queue group (per pool type).
//! - Each consumer holds a persistent multiplexed Redis connection — NOT a new
//!   connection per loop iteration. Opening a connection per BLPOP was a bug that
//!   could exhaust the Redis connection limit at high concurrency.
//! - Uses `Semaphore` to cap concurrent in-flight jobs.
//! - Jobs that fail are re-queued with incrementing `attempts` counter until
//!   `max_retries` is exhausted, then sent to the dead-letter queue.
//! - Shutdown is cooperative: the consumer sets the shutdown flag and then
//!   waits for all semaphore permits to be returned (all jobs to finish).
//!
//! # Connection strategy
//!
//! One `MultiplexedConnection` is shared across the consumer loop (BLPOP) and
//! reused. If the connection is lost (Redis restart, network blip), the consumer
//! reconnects with exponential backoff before resuming.
//!
//! Individual job tasks get their own connection for dead-letter / re-queue
//! operations so they don't block the main BLPOP loop.
//!
//! # Upstash Redis compatibility
//!
//! When using Upstash Redis via TCP (`rediss://` URL), BLPOP works normally
//! because Upstash's TCP endpoint supports all standard Redis commands.
//! Upstash's HTTP REST API does NOT support BLPOP — only use TCP (`REDIS_URL`).

use anyhow::Result;
use redis::AsyncCommands;
use std::sync::{Arc, atomic::{AtomicBool, AtomicI32, Ordering}};
use tokio::sync::Semaphore;
use tracing::{error, info, warn};

use crate::{
    config::Config,
    jobs::{
        processor::process_job,
        types::{JobEnvelope, queues},
    },
    storage::r2::R2Client,
};

/// Handle to a running consumer. Used for graceful drain.
pub struct ConsumerHandle {
    pub queue_name:          String,
    pub shutdown:            Arc<AtomicBool>,
    /// Set by the consumer loop after it has drained all in-flight permits.
    pub shutdown_confirmed:  Arc<AtomicBool>,
}

impl ConsumerHandle {
    /// Signal this consumer to stop accepting new jobs.
    pub fn signal_shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }

    /// Returns true once the consumer has confirmed it is fully drained.
    /// The consumer sets this flag just before returning from `run_consumer`.
    pub fn is_shutdown_confirmed(&self) -> bool {
        self.shutdown_confirmed.load(Ordering::SeqCst)
    }
}

/// Spawn queue consumer tasks for this worker's pool type.
///
/// The queues consumed are determined entirely by `cfg.worker_pool_type`.
/// Each worker process only consumes from its own pool's queues — this ensures
/// a CPU transcode worker never steals copy jobs and vice versa.
///
/// `active_jobs_counter` — shared atomic updated as jobs are picked up and finished,
/// read by the heartbeat loop to report utilization to the control plane.
pub async fn spawn_consumers(
    cfg:                 Config,
    redis:               redis::Client,
    r2:                  R2Client,
    active_jobs_counter: Arc<AtomicI32>,
) -> Result<Vec<ConsumerHandle>> {
    let pool_type    = cfg.worker_pool_type.clone();
    let pool_queues  = pool_type.queues();
    let concurrency  = pool_concurrency(&cfg);
    let pool_label   = pool_type.as_str();

    let cfg = Arc::new(cfg);
    let r2  = Arc::new(r2);
    let mut handles = Vec::new();

    info!(
        pool        = pool_label,
        queues      = ?pool_queues,
        concurrency = concurrency,
        "spawning worker pool consumer"
    );

    // ── Primary pool consumer ─────────────────────────────────────────────────
    {
        let handle = spawn_consumer_task(
            pool_queues,
            Arc::clone(&cfg),
            redis.clone(),
            Arc::clone(&r2),
            concurrency,
            pool_label,
            Arc::clone(&active_jobs_counter),
        );
        handles.push(handle);
    }

    // ── Webhooks: every worker also handles webhook delivery ──────────────────
    // Webhooks are lightweight HTTP calls — no harm having all workers consume them.
    // Webhooks don't count against the primary active_jobs counter (they're I/O-bound).
    {
        let webhook_counter = Arc::new(AtomicI32::new(0));
        let handle = spawn_consumer_task(
            vec![queues::WEBHOOKS],
            Arc::clone(&cfg),
            redis.clone(),
            Arc::clone(&r2),
            8,
            "webhooks",
            webhook_counter,
        );
        handles.push(handle);
    }

    info!(
        pool     = pool_label,
        consumers = handles.len(),
        "queue consumers spawned"
    );

    Ok(handles)
}

/// Determine concurrency for this worker's pool from config + pool defaults.
fn pool_concurrency(cfg: &Config) -> usize {
    use crate::config::WorkerPoolType;
    match &cfg.worker_pool_type {
        WorkerPoolType::Copy      => cfg.concurrency_clip_copy,
        WorkerPoolType::Cpu       => cfg.concurrency_transcode,
        WorkerPoolType::Thumbnail => cfg.concurrency_thumbnail,
        // For other pools, use the pool's built-in default
        other                     => other.default_concurrency(),
    }
}

// ── Internal helpers ──────────────────────────────────────────────────────────

/// Spawn a single consumer task that services one or more queues.
fn spawn_consumer_task(
    queue_names:         Vec<&'static str>,
    cfg:                 Arc<Config>,
    redis:               redis::Client,
    r2:                  Arc<R2Client>,
    max_concurrency:     usize,
    label:               &'static str,
    active_jobs_counter: Arc<AtomicI32>,
) -> ConsumerHandle {
    let shutdown            = Arc::new(AtomicBool::new(false));
    let shutdown_confirmed  = Arc::new(AtomicBool::new(false));

    let shutdown_clone           = Arc::clone(&shutdown);
    let shutdown_confirmed_clone = Arc::clone(&shutdown_confirmed);

    tokio::spawn(async move {
        run_consumer(
            queue_names,
            cfg,
            redis,
            r2,
            max_concurrency,
            shutdown_clone,
            shutdown_confirmed_clone,
            label,
            active_jobs_counter,
        ).await;
    });

    ConsumerHandle {
        queue_name: label.to_string(),
        shutdown,
        shutdown_confirmed,
    }
}

/// Main consumer loop for a set of queues.
///
/// Establishes ONE persistent multiplexed Redis connection for BLPOP at startup.
/// Reconnects with exponential backoff if the connection is lost.
/// Spawns a Tokio task per job, bounded by the semaphore.
async fn run_consumer(
    queue_names:         Vec<&'static str>,
    cfg:                 Arc<Config>,
    redis:               redis::Client,
    r2:                  Arc<R2Client>,
    max_concurrency:     usize,
    shutdown:            Arc<AtomicBool>,
    shutdown_confirmed:  Arc<AtomicBool>,
    label:               &'static str,
    active_jobs_counter: Arc<AtomicI32>,
) {
    info!(
        label           = label,
        queues          = ?queue_names,
        max_concurrency = max_concurrency,
        "consumer: starting"
    );

    let semaphore = Arc::new(Semaphore::new(max_concurrency));

    // ── Establish the persistent BLPOP connection ─────────────────────────────
    // One connection per consumer loop, established once at startup.
    // Reconnects with exponential backoff on failure (see Err(_) branch below).
    let mut conn = connect_with_backoff(&redis, label).await;

    loop {
        if shutdown.load(Ordering::SeqCst) {
            info!(label, "consumer: shutdown signal received — draining in-flight jobs");
            // Acquire ALL semaphore permits — this blocks until every in-flight
            // job task has dropped its permit (i.e. all jobs have finished).
            let _ = semaphore.acquire_many(max_concurrency as u32).await;
            info!(label, "consumer: all in-flight jobs completed — exiting");
            // Signal lifecycle/drain_consumers that this consumer is fully done.
            shutdown_confirmed.store(true, Ordering::SeqCst);
            return;
        }

        // Acquire a concurrency permit before fetching a job.
        // This means we never pop a job we can't immediately process.
        let permit = match semaphore.clone().try_acquire_owned() {
            Ok(p)  => p,
            Err(_) => {
                // At full concurrency — yield and retry without touching Redis.
                tokio::time::sleep(tokio::time::Duration::from_millis(20)).await;
                continue;
            }
        };

        // BLPOP with 2-second timeout so we can check the shutdown flag regularly.
        // Queue names are in priority order (Redis checks left to right).
        let blpop_result: redis::RedisResult<Option<(String, String)>> = {
            let mut args: Vec<&str> = queue_names.iter().map(|q| *q).collect();
            args.push("2"); // 2s timeout
            conn.blpop(&args[..], 2.0).await
        };

        match blpop_result {
            Ok(Some((_queue, raw_job))) => {
                // Parse job envelope
                let envelope: JobEnvelope = match serde_json::from_str(&raw_job) {
                    Ok(e) => e,
                    Err(e) => {
                        error!(
                            label,
                            error = %e,
                            raw   = &raw_job[..raw_job.len().min(300)],
                            "consumer: malformed job envelope — discarding"
                        );
                        drop(permit);
                        continue;
                    }
                };

                let job_id      = envelope.job_id;
                let cfg_clone   = Arc::clone(&cfg);
                let r2_clone    = Arc::clone(&r2);
                // Each job task gets its own connection for re-queue/dead-letter ops.
                // This is a lazy clone of the client — a new connection is opened
                // only when the task actually needs to write (failure path).
                let redis_clone = redis.clone();

                let counter_clone = Arc::clone(&active_jobs_counter);
                tokio::spawn(async move {
                    let _permit = permit; // hold semaphore permit until job completes
                    counter_clone.fetch_add(1, Ordering::Relaxed);

                    let mut env  = envelope;
                    env.attempts += 1;

                    let result = process_job(env.clone(), r2_clone, cfg_clone.clone()).await;
                    counter_clone.fetch_sub(1, Ordering::Relaxed);

                    match result {
                        Ok(_) => {
                            // Job completed successfully — permit is dropped by scope exit
                        }
                        Err(e) => {
                            error!(
                                label   = label,
                                job_id  = %job_id,
                                attempt = env.attempts,
                                max_retries = env.max_retries,
                                error   = %e,
                                "consumer: job failed"
                            );

                            // Re-queue or dead-letter based on attempt count
                            handle_failed_job(env, redis_clone, label).await;
                        }
                    }
                });
            }

            Ok(None) => {
                // BLPOP timeout (2s elapsed, no jobs) — release permit and loop.
                // This is normal operation when the queue is empty.
                drop(permit);
            }

            Err(e) => {
                // Redis connection error — release permit, reconnect, then continue.
                error!(label, error = %e, "consumer: BLPOP error — reconnecting");
                drop(permit);
                tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
                // Reconnect with backoff — replaces the broken connection
                conn = connect_with_backoff(&redis, label).await;
            }
        }
    }
}

/// Establish a Redis connection with exponential backoff.
/// Blocks until a connection is successfully established.
/// Used at consumer startup and after connection failures.
async fn connect_with_backoff(
    redis: &redis::Client,
    label: &'static str,
) -> redis::aio::MultiplexedConnection {
    let mut backoff_ms = 500u64;
    loop {
        match redis.get_multiplexed_async_connection().await {
            Ok(conn) => {
                info!(label, "consumer: Redis connection established");
                return conn;
            }
            Err(e) => {
                error!(
                    label,
                    error      = %e,
                    backoff_ms = backoff_ms,
                    "consumer: Redis connection failed — retrying"
                );
                tokio::time::sleep(tokio::time::Duration::from_millis(backoff_ms)).await;
                backoff_ms = (backoff_ms * 2).min(30_000); // cap at 30s
            }
        }
    }
}

/// Route a failed job to dead-letter queue or re-queue with backoff.
async fn handle_failed_job(
    env:   JobEnvelope,
    redis: redis::Client,
    label: &'static str,
) {
    let mut conn = {
        let mut retries = 5;
        let mut backoff = tokio::time::Duration::from_millis(100);
        loop {
            match redis.get_multiplexed_async_connection().await {
                Ok(c) => break c,
                Err(e) => {
                    retries -= 1;
                    if retries == 0 {
                        error!(label, job_id = %env.job_id, error = %e, "consumer: cannot re-queue — Redis unavailable after retries");
                        return;
                    }
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(tokio::time::Duration::from_secs(5));
                }
            }
        }
    };

    if env.is_exhausted() {
        warn!(
            label   = label,
            job_id  = %env.job_id,
            attempts = env.attempts,
            "consumer: job exhausted retries — moving to dead-letter queue"
        );
        let payload = serde_json::to_string(&env).unwrap_or_default();
        let _: redis::RedisResult<()> = conn.rpush(queues::DEAD_LETTER, payload).await;
    } else {
        // Exponential back-off delay before re-queuing:
        // attempts 1→2: 5s, 2→3: 10s, 3→4: 20s (capped)
        let delay_secs = (5u64 * 2u64.pow(env.attempts.saturating_sub(1) as u32)).min(60);
        tokio::time::sleep(tokio::time::Duration::from_secs(delay_secs)).await;

        // Re-queue to the original queue (RPUSH = end of queue = lower priority than new jobs)
        let queue_name = env.queue_name.as_deref().unwrap_or(label);
        let payload    = serde_json::to_string(&env).unwrap_or_default();
        let _: redis::RedisResult<()> = conn.rpush(queue_name, payload).await;

        warn!(
            label   = label,
            job_id  = %env.job_id,
            attempt = env.attempts,
            queue   = queue_name,
            delay_secs = delay_secs,
            "consumer: job re-queued with backoff"
        );
    }
}
