-- Migration 007: Media Orchestrator, stream lifecycle, usage metering
--
-- Adds:
--   • Full stream lifecycle state machine (PROVISIONING → LIVE → STOPPED)
--   • desired_state / actual_state separation for reconciler
--   • provider column on streams + media_nodes
--   • media_nodes schema alignment with handler (name, memory_percent, etc.)
--   • usage_events table for metering
--   • stream_lifecycle_events audit trail
--   • processing_jobs queue_name column for multi-queue routing

-- ─── 1. Extend media_nodes to match heartbeat handler expectations ─────────────
-- Handler references: name, memory_percent, disk_used_bytes, network_in_bps,
--   network_out_bps — original schema used hostname, memory_used_mb, disk_used_gb.
-- We add the expected columns and keep the old ones for a migration window.

ALTER TABLE media_nodes
    ADD COLUMN IF NOT EXISTS name            TEXT,
    ADD COLUMN IF NOT EXISTS memory_percent  NUMERIC(5,2),
    ADD COLUMN IF NOT EXISTS disk_used_bytes BIGINT,
    ADD COLUMN IF NOT EXISTS network_in_bps  BIGINT,
    ADD COLUMN IF NOT EXISTS network_out_bps BIGINT,
    ADD COLUMN IF NOT EXISTS provider        TEXT NOT NULL DEFAULT 'mediamtx'
                                                 CHECK (provider IN ('mediamtx','antmedia')),
    ADD COLUMN IF NOT EXISTS api_base_url    TEXT,       -- e.g. http://10.0.0.10:9997
    ADD COLUMN IF NOT EXISTS api_token_hash  TEXT,       -- bcrypt hash; actual token stored in vault
    ADD COLUMN IF NOT EXISTS rtmp_port       INTEGER NOT NULL DEFAULT 1935,
    ADD COLUMN IF NOT EXISTS hls_port        INTEGER NOT NULL DEFAULT 8888,
    ADD COLUMN IF NOT EXISTS labels          JSONB   NOT NULL DEFAULT '{}';

-- Backfill: copy hostname → name for existing rows
UPDATE media_nodes SET name = hostname WHERE name IS NULL;

-- Add NOT NULL constraint after backfill
ALTER TABLE media_nodes ALTER COLUMN name SET NOT NULL;

-- Add unique constraint on name (handler uses ON CONFLICT (name))
ALTER TABLE media_nodes ADD CONSTRAINT media_nodes_name_key UNIQUE (name);

-- ─── 2. Upgrade streams status → full lifecycle state machine ─────────────────
-- Old: CHECK (status IN ('idle','live','error','inactive'))
-- New: full lifecycle states

ALTER TABLE streams DROP CONSTRAINT IF EXISTS streams_status_check;

ALTER TABLE streams
    ADD COLUMN IF NOT EXISTS desired_state  TEXT NOT NULL DEFAULT 'stopped'
                                                 CHECK (desired_state IN ('stopped','live')),
    ADD COLUMN IF NOT EXISTS actual_state   TEXT NOT NULL DEFAULT 'stopped'
                                                 CHECK (actual_state IN (
                                                     'provisioning','ready','starting',
                                                     'live','degraded','recovering',
                                                     'stopping','stopped','failed'
                                                 )),
    ADD COLUMN IF NOT EXISTS provider       TEXT NOT NULL DEFAULT 'mediamtx'
                                                 CHECK (provider IN ('mediamtx','antmedia')),
    ADD COLUMN IF NOT EXISTS ingest_url     TEXT,     -- full RTMP ingest URL for this stream
    ADD COLUMN IF NOT EXISTS playback_url   TEXT,     -- HLS playback URL
    ADD COLUMN IF NOT EXISTS last_error     TEXT,
    ADD COLUMN IF NOT EXISTS reconciled_at  TIMESTAMPTZ;

-- Migrate old status values to new actual_state
UPDATE streams SET actual_state = 'live'    WHERE status = 'live';
UPDATE streams SET actual_state = 'failed'  WHERE status = 'error';
UPDATE streams SET actual_state = 'stopped' WHERE status IN ('idle','inactive');

-- Update status CHECK constraint to include all historical values during transition
ALTER TABLE streams ADD CONSTRAINT streams_status_check
    CHECK (status IN ('idle','live','error','inactive','stopped'));

-- Normalize status column to 'stopped' going forward (actual_state is now authoritative)
UPDATE streams SET status = 'stopped' WHERE status IN ('idle','inactive');

-- ─── 3. Stream lifecycle events (immutable audit trail) ────────────────────────
CREATE TABLE IF NOT EXISTS stream_lifecycle_events (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    stream_id       UUID        NOT NULL REFERENCES streams(id) ON DELETE CASCADE,
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    event_type      TEXT        NOT NULL,  -- stream.started, stream.stopped, stream.failed, etc.
    from_state      TEXT,
    to_state        TEXT,
    media_node_id   UUID        REFERENCES media_nodes(id),
    metadata        JSONB       NOT NULL DEFAULT '{}',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX stream_lifecycle_events_stream_idx ON stream_lifecycle_events (stream_id, created_at);
CREATE INDEX stream_lifecycle_events_org_idx    ON stream_lifecycle_events (organization_id, created_at);

-- ─── 4. Usage events (metering) ────────────────────────────────────────────────
-- Every expensive operation emits a metering event.
-- Aggregated by a background job into usage_summaries.

CREATE TABLE IF NOT EXISTS usage_events (
    id              UUID        NOT NULL DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    event_type      TEXT        NOT NULL
                                    CHECK (event_type IN (
                                        'stream_minute',
                                        'clip_minute',
                                        'transcode_minute',
                                        'ai_minute',
                                        'storage_added_bytes',
                                        'storage_removed_bytes',
                                        'bandwidth_bytes'
                                    )),
    resource_type   TEXT        NOT NULL,  -- stream | clip | asset | recording
    resource_id     UUID        NOT NULL,
    quantity        BIGINT      NOT NULL DEFAULT 1,
    unit            TEXT        NOT NULL DEFAULT 'count',  -- minutes | bytes | count
    metadata        JSONB       NOT NULL DEFAULT '{}',
    recorded_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (id, recorded_at)
) PARTITION BY RANGE (recorded_at);

-- Partitions
CREATE TABLE IF NOT EXISTS usage_events_2024 PARTITION OF usage_events
    FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');
CREATE TABLE IF NOT EXISTS usage_events_2025 PARTITION OF usage_events
    FOR VALUES FROM ('2025-01-01') TO ('2026-01-01');
CREATE TABLE IF NOT EXISTS usage_events_default PARTITION OF usage_events DEFAULT;

CREATE INDEX usage_events_org_idx  ON usage_events (organization_id, recorded_at);
CREATE INDEX usage_events_type_idx ON usage_events (organization_id, event_type, recorded_at);

-- ─── 5. Usage summaries (pre-aggregated for quota checks) ─────────────────────
CREATE TABLE IF NOT EXISTS usage_summaries (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    period_start    TIMESTAMPTZ NOT NULL,
    period_end      TIMESTAMPTZ NOT NULL,
    period_type     TEXT        NOT NULL CHECK (period_type IN ('hour','day','month')),
    event_type      TEXT        NOT NULL,
    total_quantity  BIGINT      NOT NULL DEFAULT 0,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (organization_id, period_start, period_type, event_type)
);

CREATE INDEX usage_summaries_org_idx ON usage_summaries (organization_id, period_start);

-- ─── 6. Add queue_name to processing_jobs ─────────────────────────────────────
-- Enables separate Redis queue routing per job type.

ALTER TABLE processing_jobs
    ADD COLUMN IF NOT EXISTS queue_name TEXT NOT NULL DEFAULT 'default'
                                             CHECK (queue_name IN (
                                                 'clip-copy-high',
                                                 'clip-copy-normal',
                                                 'clip-copy-low',
                                                 'clip-transcode',
                                                 'thumbnail',
                                                 'caption',
                                                 'transcription',
                                                 'ai-analysis',
                                                 'webhooks',
                                                 'notifications',
                                                 'default'
                                             )),
    ADD COLUMN IF NOT EXISTS result     JSONB;

-- Backfill queue_name from job_type
UPDATE processing_jobs SET queue_name = CASE
    WHEN job_type = 'clip_copy'       THEN 'clip-copy-normal'
    WHEN job_type = 'clip_transcode'  THEN 'clip-transcode'
    WHEN job_type = 'thumbnail'       THEN 'thumbnail'
    WHEN job_type = 'caption'         THEN 'caption'
    WHEN job_type = 'transcription'   THEN 'transcription'
    WHEN job_type = 'ai_analysis'     THEN 'ai-analysis'
    ELSE 'default'
END;

-- Index for queue-based polling
CREATE INDEX processing_jobs_queue_idx ON processing_jobs (queue_name, status, priority, enqueued_at);

-- ─── 7. Node token table (for per-node auth tokens) ───────────────────────────
-- Each media node and worker gets its own opaque token.
-- The token itself is never stored — only its SHA-256 hash.

CREATE TABLE IF NOT EXISTS node_tokens (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    node_type       TEXT        NOT NULL CHECK (node_type IN ('media_node','worker')),
    node_id         UUID        NOT NULL,  -- references media_nodes.id or worker_id
    token_hash      TEXT        NOT NULL UNIQUE,  -- SHA-256(token), hex-encoded
    label           TEXT,
    last_used_at    TIMESTAMPTZ,
    expires_at      TIMESTAMPTZ,
    revoked_at      TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX node_tokens_hash_idx    ON node_tokens (token_hash) WHERE revoked_at IS NULL;
CREATE INDEX node_tokens_node_idx    ON node_tokens (node_type, node_id);

-- ─── 8. RLS for new tables ─────────────────────────────────────────────────────
ALTER TABLE stream_lifecycle_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE usage_events            ENABLE ROW LEVEL SECURITY;
ALTER TABLE usage_summaries         ENABLE ROW LEVEL SECURITY;

-- RLS policies (using helpers from migration 005)
CREATE POLICY tenant_isolation ON stream_lifecycle_events
    USING (organization_id = app_current_org_id());

CREATE POLICY tenant_isolation ON usage_events
    USING (organization_id = app_current_org_id());

CREATE POLICY tenant_isolation ON usage_summaries
    USING (organization_id = app_current_org_id());

-- ─── 9. updated_at trigger for usage_summaries ────────────────────────────────
CREATE TRIGGER set_updated_at BEFORE UPDATE ON usage_summaries
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();
