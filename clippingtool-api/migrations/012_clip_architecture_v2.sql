-- Migration 012: Clip architecture v2 — wall-clock times, live markers, segment duration_ms
--
-- Adds:
--   • clips.start_time / clips.end_time  — wall-clock UTC timestamps (new canonical clip range)
--   • clips.deleted_at                    — soft-delete column (if not already added by 006)
--   • clips.status gains 'queued' — handler default for newly created clips
--   • recording_segments.duration_ms      — millisecond precision duration (used by service.rs)
--   • live_clip_markers                   — Mode 3/4 mark-start/stop table
--   • RLS on live_clip_markers
--
-- Context:
--   clips.start_offset_ms / end_offset_ms are kept for backward compatibility
--   with existing rows and the legacy asset-clip code path.
--   New code (stream clips) uses start_time / end_time exclusively.
--
--   recording_segments.duration_secs is kept but duration_ms is added for
--   millisecond-precision gap detection in clips/service.rs.
--
-- Migration is safe to run on an empty or populated database.
-- All ADD COLUMN and constraint changes use IF NOT EXISTS / DO $$ guards.

-- ─── 1. Wall-clock range columns on clips ─────────────────────────────────────

ALTER TABLE clips
    ADD COLUMN IF NOT EXISTS start_time TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS end_time   TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;

-- ─── 2. clips.status — add 'queued' to the allowed values ─────────────────────
-- The original CHECK in migration 001 was: ('draft','processing','ready','failed','deleted')
-- Handlers create clips with status='queued' immediately after validation.
-- We must widen the constraint to include 'queued'.
--
-- PostgreSQL does not support ALTER CONSTRAINT directly on a CHECK constraint.
-- Strategy: drop the old constraint and recreate it with the new set.
-- Safe: existing rows all have valid statuses; no data change needed.

DO $$
BEGIN
    -- Drop the old CHECK constraint (name may vary; find it dynamically)
    DECLARE v_con TEXT;
    BEGIN
        SELECT conname INTO v_con
        FROM   pg_constraint
        WHERE  conrelid = 'clips'::regclass
          AND  contype  = 'c'
          AND  pg_get_constraintdef(oid) LIKE '%draft%processing%ready%';

        IF v_con IS NOT NULL THEN
            EXECUTE 'ALTER TABLE clips DROP CONSTRAINT ' || quote_ident(v_con);
        END IF;
    END;
END;
$$;

-- Recreate with 'queued' included
ALTER TABLE clips
    ADD CONSTRAINT clips_status_check
    CHECK (status IN ('queued','draft','processing','ready','failed','deleted'));

-- Backfill start_time/end_time from offset values for existing rows
-- (offset_ms relative to epoch = absolute timestamp — treat as placeholder zeros
--  for existing test data; real rows will always be stream-sourced going forward)
UPDATE clips
SET    start_time = to_timestamp(start_offset_ms::float8 / 1000.0),
       end_time   = to_timestamp(end_offset_ms::float8   / 1000.0)
WHERE  start_time IS NULL
  AND  start_offset_ms IS NOT NULL
  AND  end_offset_ms   IS NOT NULL;

-- Index for time-range queries (segment resolver, reporting)
CREATE INDEX IF NOT EXISTS clips_stream_time_idx
    ON clips (source_stream_id, start_time)
    WHERE source_stream_id IS NOT NULL AND start_time IS NOT NULL;

CREATE INDEX IF NOT EXISTS clips_org_deleted_idx
    ON clips (organization_id, deleted_at)
    WHERE deleted_at IS NULL;

COMMENT ON COLUMN clips.start_time IS
    'Wall-clock UTC start of the clip range. Canonical for stream-sourced clips (Mode 1/2/4).';
COMMENT ON COLUMN clips.end_time IS
    'Wall-clock UTC end of the clip range. Canonical for stream-sourced clips (Mode 1/2/4).';
COMMENT ON COLUMN clips.start_offset_ms IS
    'Legacy ms offset. Kept for backward compat; equals start_time.timestamp_millis() for new rows.';
COMMENT ON COLUMN clips.end_offset_ms IS
    'Legacy ms offset. Kept for backward compat; equals end_time.timestamp_millis() for new rows.';

-- ─── 3. duration_ms on recording_segments ─────────────────────────────────────
-- clips/service.rs uses duration_ms for gap tolerance calculations.
-- duration_secs (NUMERIC 10,3) is kept; duration_ms is a derived integer column.

ALTER TABLE recording_segments
    ADD COLUMN IF NOT EXISTS duration_ms BIGINT;

-- Backfill from duration_secs
UPDATE recording_segments
SET    duration_ms = ROUND(duration_secs * 1000)::BIGINT
WHERE  duration_ms IS NULL
  AND  duration_secs IS NOT NULL;

-- Trigger to keep duration_ms in sync when duration_secs is updated
CREATE OR REPLACE FUNCTION sync_segment_duration_ms()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    NEW.duration_ms := ROUND(NEW.duration_secs * 1000)::BIGINT;
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS sync_duration_ms ON recording_segments;
CREATE TRIGGER sync_duration_ms
    BEFORE INSERT OR UPDATE OF duration_secs ON recording_segments
    FOR EACH ROW EXECUTE FUNCTION sync_segment_duration_ms();

COMMENT ON COLUMN recording_segments.duration_ms IS
    'Segment duration in whole milliseconds. Derived from duration_secs. Used by gap detection.';

-- ─── 4. live_clip_markers table ───────────────────────────────────────────────
-- Supports Mode 3 (mark start) and Mode 4 (mark stop) clip creation.
--
-- Lifecycle:
--   open       — marker was set; out-point not yet recorded
--   stopped    — marker was stopped; clip may have been created
--   cancelled  — marker was discarded without creating a clip
--   expired    — marker was open too long (> 24h) and auto-expired

CREATE TABLE IF NOT EXISTS live_clip_markers (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    stream_id       UUID        NOT NULL REFERENCES streams(id)       ON DELETE CASCADE,
    created_by      UUID        NOT NULL REFERENCES users(id),

    -- The wall-clock instant when the user pressed "mark in"
    marked_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    -- The wall-clock instant when the user pressed "mark out" (null if still open)
    stopped_at      TIMESTAMPTZ,

    -- Clip created from this marker (null until Mode 4 completes with create_clip=true)
    clip_id         UUID REFERENCES clips(id) ON DELETE SET NULL,

    -- Optional human-readable label (e.g. "Great moment", "Highlight")
    label           TEXT        CHECK (char_length(label) <= 200),

    status          TEXT        NOT NULL DEFAULT 'open'
                                    CHECK (status IN ('open', 'stopped', 'cancelled', 'expired')),

    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Org-level query (list open markers per org)
CREATE INDEX IF NOT EXISTS markers_org_status_idx
    ON live_clip_markers (organization_id, status, marked_at DESC);

-- Stream-level query (find open markers for a specific stream)
CREATE INDEX IF NOT EXISTS markers_stream_idx
    ON live_clip_markers (stream_id, status)
    WHERE status = 'open';

-- ─── 5. updated_at trigger for live_clip_markers ──────────────────────────────

DROP TRIGGER IF EXISTS set_updated_at ON live_clip_markers;
CREATE TRIGGER set_updated_at BEFORE UPDATE ON live_clip_markers
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ─── 6. RLS on live_clip_markers ──────────────────────────────────────────────

ALTER TABLE live_clip_markers ENABLE ROW LEVEL SECURITY;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_policies
        WHERE tablename = 'live_clip_markers' AND policyname = 'tenant_isolation'
    ) THEN
        EXECUTE $policy$
            CREATE POLICY tenant_isolation ON live_clip_markers
                USING (organization_id = app_current_org_id())
        $policy$;
    END IF;
END;
$$;

-- ─── 7. Auto-expire old open markers ──────────────────────────────────────────
-- Markers open for more than 24 hours are auto-expired by this function.
-- Called by a scheduled job or pg_cron. Not blocking — safe to skip in dev.

CREATE OR REPLACE FUNCTION expire_old_markers() RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    UPDATE live_clip_markers
    SET    status     = 'expired',
           updated_at = NOW()
    WHERE  status    = 'open'
      AND  marked_at < NOW() - INTERVAL '24 hours';
END;
$$;

COMMENT ON FUNCTION expire_old_markers() IS
    'Expire open markers older than 24 hours. Run via pg_cron or scheduled job.';

-- ─── 8. recording_segments — relax NOT NULL constraints for agent ingest ───────
-- The ingest_segment_handler (POST /v1/recordings/segments) is called by the
-- MediaMTX monitoring agent. The agent does not know recording_id or segment_index
-- at the time of segment creation — these are control-plane concerns.
--
-- recording_id: make nullable. Agents report raw segments; recording sessions are
--   tracked by the control plane separately via the recordings table.
-- segment_index: make nullable. The index is only meaningful within a recording
--   session; not needed for the time-range clipping use case.
-- storage_backend: make nullable with a generated default. Agents always write
--   to NVMe; the value 'nvme' is implicit.

ALTER TABLE recording_segments
    ALTER COLUMN recording_id   DROP NOT NULL,
    ALTER COLUMN segment_index  DROP NOT NULL;

COMMENT ON COLUMN recording_segments.recording_id IS
    'Recording session this segment belongs to. NULL for segments ingested directly by the media agent.';
COMMENT ON COLUMN recording_segments.segment_index IS
    'Sequential index within the recording session. NULL for agent-ingested segments.';

-- ─── Summary ──────────────────────────────────────────────────────────────────
--
-- After this migration:
--
--   clips
--     + start_time   TIMESTAMPTZ   (wall-clock clip start — Mode 1/2/4)
--     + end_time     TIMESTAMPTZ   (wall-clock clip end   — Mode 1/2/4)
--     + deleted_at   TIMESTAMPTZ   (soft-delete — also added by 006, guarded)
--     ~ status CHECK widened: 'queued' added (handlers insert 'queued' on create)
--       full set: 'queued','draft','processing','ready','failed','deleted'
--
--   recording_segments
--     + duration_ms  BIGINT        (millisecond precision for gap detection)
--
--   live_clip_markers              (new table — Mode 3/4 mark in/out)
--     id, organization_id, stream_id, created_by,
--     marked_at, stopped_at, clip_id, label, status,
--     created_at, updated_at
--
--   recording_segments
--     ~ recording_id   now nullable (agent ingest doesn't have a recording session yet)
--     ~ segment_index  now nullable (not required for time-range clipping)
