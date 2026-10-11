-- Migration 010: Global multi-region media orchestration
--
-- Adds geography and processing-locality columns to media_nodes so the
-- placement scheduler can score candidates by broadcaster proximity,
-- platform network quality, and co-located processing region.
--
-- Also adds broadcaster_country to stream placement tracking so the
-- placement decision can be audited and replayed.
--
-- Philosophy:
--   "Nearest" is one factor, not the only factor.
--   score = slot(35) + cpu(20) + network(20) + disk(10) + geo(15)
--
-- These columns are ALL nullable — nodes registered before this migration
-- continue to work with the old scoring (geo_score defaults to 7.5/15 = neutral).

-- ─── 1. Geography columns on media_nodes ─────────────────────────────────────

ALTER TABLE media_nodes
    -- ISO 3166-1 alpha-2 country code. Example: 'IN', 'DE', 'US', 'SG'
    ADD COLUMN IF NOT EXISTS country                TEXT,

    -- Human-readable city name for display/admin. Example: 'Mumbai', 'Frankfurt'
    ADD COLUMN IF NOT EXISTS city                   TEXT,

    -- WGS84 coordinates for haversine distance calculation.
    -- Precision: 6 decimal places ≈ ±0.1m (sufficient for city-level scoring).
    ADD COLUMN IF NOT EXISTS latitude               NUMERIC(9,6),
    ADD COLUMN IF NOT EXISTS longitude              NUMERIC(9,6),

    -- Operator-measured latency from key broadcaster source cities.
    -- JSON structure: { "in-mumbai": 12, "in-delhi": 18, "eu-frankfurt": 145, ... }
    -- Values are P50 RTT in milliseconds. Populated by ops team after benchmarking.
    -- NULL = unknown (falls back to coordinate-based haversine estimate).
    ADD COLUMN IF NOT EXISTS latency_profile        JSONB   NOT NULL DEFAULT '{}',

    -- Which FFmpeg processing region serves this media node.
    -- Streams ingested here will prefer workers in this region for clip jobs.
    -- Example: 'ap-south', 'eu-central', 'us-east'
    -- NULL = global (any worker pool may handle jobs from this node)
    ADD COLUMN IF NOT EXISTS processing_region      TEXT,

    -- Operator-measured network quality score to major platform CDNs (0-100).
    -- Higher = better peering to YouTube/Facebook/Twitch egress points.
    -- Used to prefer nodes with better upstream connectivity for restreaming.
    -- NULL = unknown → defaults to 50 (neutral) in scoring.
    ADD COLUMN IF NOT EXISTS network_quality_score  NUMERIC(5,2);

COMMENT ON COLUMN media_nodes.country IS
    'ISO 3166-1 alpha-2 country code. Set when provisioning the node.';
COMMENT ON COLUMN media_nodes.city IS
    'Human-readable city name for display (e.g. Mumbai, Frankfurt).';
COMMENT ON COLUMN media_nodes.latitude IS
    'WGS84 latitude for haversine-based proximity scoring.';
COMMENT ON COLUMN media_nodes.longitude IS
    'WGS84 longitude for haversine-based proximity scoring.';
COMMENT ON COLUMN media_nodes.latency_profile IS
    'Operator-measured P50 RTT (ms) from source cities. Keys: region slugs. Values: milliseconds. Overrides haversine estimate.';
COMMENT ON COLUMN media_nodes.processing_region IS
    'Preferred FFmpeg worker region for jobs originating from this node. NULL = accept jobs from any region.';
COMMENT ON COLUMN media_nodes.network_quality_score IS
    'Peering quality to YouTube/Facebook CDN (0-100). Higher = better restream path. Populated by operator after network benchmarking. NULL -> 50 (neutral).';

-- ─── 2. Validate constraint on country ────────────────────────────────────────
-- Accept 2-char ISO codes only. NULL is allowed (for legacy/unconfigured nodes).

ALTER TABLE media_nodes
    ADD CONSTRAINT media_nodes_country_len
        CHECK (country IS NULL OR LENGTH(country) = 2);

-- ─── 3. Track broadcaster geo on stream placement ─────────────────────────────
-- When a stream is created, the API captures the broadcaster's approximate
-- country from the Cloudflare CF-IPCountry header and stores it here.
-- This enables placement audit (why was this node chosen?) and future
-- latency analytics.

ALTER TABLE streams
    ADD COLUMN IF NOT EXISTS broadcaster_country   TEXT,
    ADD COLUMN IF NOT EXISTS placement_score       NUMERIC(6,2);

COMMENT ON COLUMN streams.broadcaster_country IS
    'ISO 3166-1 alpha-2 code from CF-IPCountry header at stream creation time.';
COMMENT ON COLUMN streams.placement_score IS
    'Composite placement score of the selected node at assignment time (0-100).';

-- ─── 4. Add processing_region to worker_pool_members ──────────────────────────
-- Workers declare their region at registration time.
-- This allows the clips handler to route job payloads to the correct region's
-- queues in Phase 2 (region-scoped queues).

-- processing_region already exists as `region` column — it was added in migration 008.
-- Add a display alias for clarity in the Phase 2 queue routing.
-- No schema change needed here — `region` column in worker_pool_members is sufficient.

-- ─── 5. Region-scoped queue name helper ───────────────────────────────────────
-- Stores the mapping of media-node regions to their preferred processing regions.
-- Used by the clips handler when region-scoped queues are enabled (Phase 2).
-- For Phase 1, this table is populated but not yet enforced.

CREATE TABLE IF NOT EXISTS region_processing_map (
    media_region        TEXT    NOT NULL PRIMARY KEY,
    processing_region   TEXT    NOT NULL,
    -- Comma-separated queue name overrides. NULL = use global queue names.
    queue_prefix        TEXT,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

COMMENT ON TABLE region_processing_map IS
    'Maps media ingestion regions to their preferred FFmpeg processing regions. Phase 2: enables region-scoped Redis queues for lower cross-region traffic.';

-- Seed initial region mappings (update for actual topology)
INSERT INTO region_processing_map (media_region, processing_region, queue_prefix)
VALUES
    ('ap-south',   'ap-south',   NULL),   -- India: process locally
    ('ap-southeast','ap-southeast', NULL), -- Singapore: process locally
    ('eu-central', 'eu-central', NULL),   -- Europe: process locally
    ('us-east',    'us-east',    NULL),   -- US East: process locally
    ('us-west',    'us-west',    NULL),   -- US West: process locally
    ('default',    'default',    NULL)    -- Fallback: global queues
ON CONFLICT (media_region) DO NOTHING;

-- ─── 6. Backfill known nodes with geo data ────────────────────────────────────
-- Operators should update these after running this migration.
-- Example backfill for nodes named by region convention:

UPDATE media_nodes
SET processing_region = 'default'
WHERE processing_region IS NULL;

-- ─── 7. Index for geo-based queries ──────────────────────────────────────────

CREATE INDEX IF NOT EXISTS media_nodes_country_idx
    ON media_nodes (country) WHERE country IS NOT NULL;

CREATE INDEX IF NOT EXISTS media_nodes_processing_region_idx
    ON media_nodes (processing_region) WHERE processing_region IS NOT NULL;
