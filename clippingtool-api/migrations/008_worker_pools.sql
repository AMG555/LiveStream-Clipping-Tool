-- Migration 008: Worker pool specialization + queue scaling signals
--
-- Adds:
--   • processing_jobs.worker_pool_type — routes jobs to the right pool
--   • queue_depth_snapshots — point-in-time queue depth for autoscaling signals
--   • worker_pool_stats — registered worker pools + their current load
--   • MediaMTX capacity_notes column for operator documentation

-- ─── 1. Add worker_pool_type to processing_jobs ───────────────────────────────
-- This tells the dispatcher which worker pool should handle this job.
-- Copy/remux jobs go to the 'copy' pool; transcode jobs go to the 'cpu' pool etc.

ALTER TABLE processing_jobs
    ADD COLUMN IF NOT EXISTS worker_pool_type TEXT NOT NULL DEFAULT 'copy'
                                                   CHECK (worker_pool_type IN (
                                                       'copy',         -- stream copy, no encode (cheapest)
                                                       'cpu',          -- CPU transcoding (expensive)
                                                       'gpu',          -- GPU transcoding (Phase 3)
                                                       'subtitle',     -- subtitle/caption extraction
                                                       'thumbnail',    -- frame extraction
                                                       'ai',           -- AI analysis (Phase 3)
                                                       'export'        -- multi-format export
                                                   ));

-- Backfill from job_type
UPDATE processing_jobs SET worker_pool_type = CASE
    WHEN job_type = 'clip_copy'      THEN 'copy'
    WHEN job_type = 'clip_transcode' THEN 'cpu'
    WHEN job_type = 'thumbnail'      THEN 'thumbnail'
    WHEN job_type = 'caption'        THEN 'subtitle'
    WHEN job_type = 'transcription'  THEN 'subtitle'
    WHEN job_type = 'ai_analysis'    THEN 'ai'
    ELSE 'copy'
END;

CREATE INDEX processing_jobs_pool_idx
    ON processing_jobs (worker_pool_type, status, priority, enqueued_at);

-- ─── 2. Queue depth snapshots — autoscaling signals ───────────────────────────
-- Every minute a background job records queue depth + oldest job age.
-- External autoscalers (Hetzner API, Vultr API, etc.) poll this table
-- to decide when to spin up or down worker instances.

CREATE TABLE IF NOT EXISTS queue_depth_snapshots (
    id              UUID        NOT NULL DEFAULT gen_random_uuid(),
    queue_name      TEXT        NOT NULL,
    worker_pool     TEXT        NOT NULL,
    depth           INTEGER     NOT NULL DEFAULT 0,
    oldest_job_age_secs INTEGER,   -- NULL if queue is empty
    active_workers  INTEGER     NOT NULL DEFAULT 0,
    recorded_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (id, recorded_at)
) PARTITION BY RANGE (recorded_at);

CREATE TABLE IF NOT EXISTS queue_depth_snapshots_2025
    PARTITION OF queue_depth_snapshots
    FOR VALUES FROM ('2025-01-01') TO ('2026-01-01');
CREATE TABLE IF NOT EXISTS queue_depth_snapshots_default
    PARTITION OF queue_depth_snapshots DEFAULT;

CREATE INDEX queue_depth_snapshots_pool_idx
    ON queue_depth_snapshots (worker_pool, recorded_at DESC);

-- ─── 3. Worker pool registry ──────────────────────────────────────────────────
-- Each physical worker registers which pool it belongs to.
-- The orchestrator uses this to compute actual vs needed capacity per pool.

CREATE TABLE IF NOT EXISTS worker_pool_members (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    worker_id       TEXT        NOT NULL UNIQUE,
    worker_pool     TEXT        NOT NULL
                                    CHECK (worker_pool IN (
                                        'copy', 'cpu', 'gpu', 'subtitle', 'thumbnail', 'ai', 'export',
                                        'heavy', 'publishing', 'all'
                                    )),
    region          TEXT        NOT NULL DEFAULT 'default',
    state           TEXT        NOT NULL DEFAULT 'ready'
                                    CHECK (state IN ('ready','busy','draining','offline')),
    active_jobs     INTEGER     NOT NULL DEFAULT 0,
    max_concurrency INTEGER     NOT NULL DEFAULT 4,
    last_heartbeat_at TIMESTAMPTZ,
    registered_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX worker_pool_members_pool_idx
    ON worker_pool_members (worker_pool, state, last_heartbeat_at);

CREATE TRIGGER set_updated_at BEFORE UPDATE ON worker_pool_members
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ─── 4. Add capacity_notes to media_nodes ─────────────────────────────────────
-- Operator-managed field: benchmark results, known limits, provisioning notes.
-- e.g. "Benchmarked at 25 × 1080p30 6Mbps with DVR. Cap at 20 (70% margin)."

ALTER TABLE media_nodes
    ADD COLUMN IF NOT EXISTS capacity_notes        TEXT,
    ADD COLUMN IF NOT EXISTS benchmark_bitrate_kbps INTEGER,    -- max tested aggregate bitrate
    ADD COLUMN IF NOT EXISTS benchmark_streams     INTEGER,    -- max tested concurrent streams
    ADD COLUMN IF NOT EXISTS benchmark_at          TIMESTAMPTZ;

COMMENT ON COLUMN media_nodes.capacity_streams IS
    'Soft capacity cap for placement scheduler. Should be ~70% of benchmark_streams.';
COMMENT ON COLUMN media_nodes.benchmark_streams IS
    'Actual tested max streams at benchmark_bitrate_kbps. Run load test to populate this.';
