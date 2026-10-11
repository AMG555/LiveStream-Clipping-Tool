-- Migration 027: Hybrid DVR v2 Hardening (Architecture Revision 2)
--
-- 1. Updates `recording_segments` with frame-accurate timing (seq, PTS, wall-clock, discontinuity)
--    and deterministic R2 keys + verification checksums.
-- 2. Adds `dvr_window_hours` to `organizations` (default 48h per CLIP-08).
-- 3. Creates `hourly_manifests` table for sealed hourly R2 manifests.
-- 4. Creates `restore_tests` table for automated disaster recovery verification.

-- ─── 1. Columns on recording_segments ───────────────────────────────────────

ALTER TABLE recording_segments
    ADD COLUMN IF NOT EXISTS seq           BIGINT,
    ADD COLUMN IF NOT EXISTS wall_start    TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS wall_end      TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS pts_start     BIGINT,
    ADD COLUMN IF NOT EXISTS pts_end       BIGINT,
    ADD COLUMN IF NOT EXISTS discontinuity BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS object_key    TEXT,
    ADD COLUMN IF NOT EXISTS checksum      TEXT,
    ADD COLUMN IF NOT EXISTS verified_at   TIMESTAMPTZ;

-- Backfill wall_start from start_time where missing
UPDATE recording_segments
SET    wall_start = start_time
WHERE  wall_start IS NULL AND start_time IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_recording_segments_stream_seq
    ON recording_segments (stream_id, seq);

CREATE INDEX IF NOT EXISTS idx_recording_segments_wall_start
    ON recording_segments (stream_id, wall_start);

CREATE INDEX IF NOT EXISTS idx_recording_segments_object_key
    ON recording_segments (object_key);

-- ─── 2. Organization DVR Retention Window ───────────────────────────────────

ALTER TABLE organizations
    ADD COLUMN IF NOT EXISTS dvr_window_hours INTEGER NOT NULL DEFAULT 48;

COMMENT ON COLUMN organizations.dvr_window_hours IS
    'Configured private DVR retention window in hours (default 48h; customizable per-tenant in CLIP-08).';

-- ─── 3. Hourly Sealed Manifests ─────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS hourly_manifests (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID NOT NULL REFERENCES organizations(id),
    stream_id       UUID NOT NULL REFERENCES streams(id) ON DELETE CASCADE,
    hour_timestamp  TIMESTAMPTZ NOT NULL,
    manifest_key    TEXT NOT NULL,
    segment_count   INTEGER NOT NULL,
    total_bytes     BIGINT NOT NULL,
    is_complete     BOOLEAN NOT NULL DEFAULT TRUE,
    sealed_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT uq_stream_hour UNIQUE(stream_id, hour_timestamp)
);

CREATE INDEX IF NOT EXISTS idx_hourly_manifests_stream_hour
    ON hourly_manifests (stream_id, hour_timestamp DESC);

CREATE INDEX IF NOT EXISTS idx_hourly_manifests_org
    ON hourly_manifests (organization_id, hour_timestamp DESC);

ALTER TABLE hourly_manifests ENABLE ROW LEVEL SECURITY;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_policies
        WHERE tablename = 'hourly_manifests' AND policyname = 'tenant_isolation'
    ) THEN
        EXECUTE $policy$
            CREATE POLICY tenant_isolation ON hourly_manifests
                USING (
                    organization_id = app_current_org_id()
                );
        $policy$;
    END IF;
END;
$$;

-- ─── 4. Automated Restore Tests ─────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS restore_tests (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    stream_id       UUID NOT NULL REFERENCES streams(id) ON DELETE CASCADE,
    hour_timestamp  TIMESTAMPTZ NOT NULL,
    status          TEXT NOT NULL, -- 'passed', 'failed', 'running'
    duration_ms     INTEGER,
    error_message   TEXT,
    tested_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_restore_tests_stream
    ON restore_tests (stream_id, tested_at DESC);
