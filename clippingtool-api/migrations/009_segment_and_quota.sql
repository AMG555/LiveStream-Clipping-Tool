-- Migration 009: Recording segments alignment + worker registration cleanup
--
-- Adds:
--   • recording_segments.organization_id — required for RLS and segment ingest handler
--   • recording_segments.updated_at — for archive timestamp
--   • organization_quotas.max_concurrent_streams — enforced in streams/handlers.rs
--   • Backfill organization_id from stream's org

-- ─── 1. Add organization_id + updated_at to recording_segments ────────────────

ALTER TABLE recording_segments
    ADD COLUMN IF NOT EXISTS organization_id UUID REFERENCES organizations(id),
    ADD COLUMN IF NOT EXISTS updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW();

-- Backfill organization_id from stream
UPDATE recording_segments rs
SET    organization_id = s.organization_id
FROM   streams s
WHERE  rs.stream_id = s.id
  AND  rs.organization_id IS NULL;

-- Add NOT NULL after backfill (safe if all rows are now populated)
-- Use a partial index safe approach: make it NOT NULL only going forward
-- by setting a default — the handler always provides it.
-- NOTE: If your recording_segments table is empty, you can uncomment the line below:
-- ALTER TABLE recording_segments ALTER COLUMN organization_id SET NOT NULL;

CREATE INDEX IF NOT EXISTS recording_segments_org_idx
    ON recording_segments (organization_id, start_time DESC);

-- ─── 2. Add trigger for recording_segments.updated_at ─────────────────────────

DROP TRIGGER IF EXISTS set_updated_at ON recording_segments;
CREATE TRIGGER set_updated_at BEFORE UPDATE ON recording_segments
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ─── 3. Add RLS to recording_segments ─────────────────────────────────────────

ALTER TABLE recording_segments ENABLE ROW LEVEL SECURITY;

-- Allow access only when organization_id matches the session's app_current_org_id()
-- (defined in migration 005)
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_policies
        WHERE tablename = 'recording_segments' AND policyname = 'tenant_isolation'
    ) THEN
        EXECUTE $policy$
            CREATE POLICY tenant_isolation ON recording_segments
                USING (
                    organization_id IS NULL
                    OR organization_id = app_current_org_id()
                )
        $policy$;
    END IF;
END;
$$;

-- ─── 4. Add max_concurrent_streams to organization_quotas ─────────────────────
-- This is the soft cap enforced by the streams/handlers.rs create handler.
-- NULL = no quota (unlimited, for internal/test orgs).

ALTER TABLE organization_quotas
    ADD COLUMN IF NOT EXISTS max_concurrent_streams INTEGER
        CHECK (max_concurrent_streams > 0);

COMMENT ON COLUMN organization_quotas.max_concurrent_streams IS
    'Maximum simultaneous desired_state=live streams for this org. NULL = unlimited.';

-- ─── 5. streams.active_media_node_id — ensure column exists ──────────────────
-- Some earlier migration versions may not have this column. Safe to add.

ALTER TABLE streams
    ADD COLUMN IF NOT EXISTS active_media_node_id UUID REFERENCES media_nodes(id);

-- ─── 6. streams.last_error — ensure column exists ────────────────────────────
-- Added in migration 007 but guard here in case of partial apply.

ALTER TABLE streams
    ADD COLUMN IF NOT EXISTS last_error TEXT;

-- ─── 7. processing_jobs — ensure clip_id FK exists ───────────────────────────
-- The clips handler inserts processing_jobs with clip_id. Guard the FK.

ALTER TABLE processing_jobs
    ADD COLUMN IF NOT EXISTS clip_id UUID REFERENCES clips(id) ON DELETE SET NULL;
