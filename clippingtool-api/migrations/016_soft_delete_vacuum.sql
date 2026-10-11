-- Migration 016: Soft-delete vacuum jobs + storage_bytes column
--
-- Addresses two concerns:
--
-- 1. VACUUM JOBS — Soft-deleted rows (deleted_at IS NOT NULL) accumulate forever.
--    We add a PostgreSQL cron job (via pg_cron if available) that hard-deletes
--    rows older than 90 days every night at 02:00 UTC.
--    If pg_cron is not installed, the function can be called from an external
--    scheduler (e.g. a Cloud Scheduler → Cloud Run, or a cron worker container).
--
-- 2. STORAGE_BYTES — The /v1/dashboard/stats endpoint currently estimates storage
--    as ready_clips × 100 MB. This migration adds a real `storage_bytes` column
--    to `clips` so we can track actual R2 object sizes when the worker completes
--    the upload. The column is nullable; NULL means "not tracked yet".
--
-- Both changes are non-breaking and additive-only.

-- ── 1. Add storage_bytes to clips ───────────────────────────────────────────
ALTER TABLE clips
    ADD COLUMN IF NOT EXISTS storage_bytes BIGINT DEFAULT NULL;

COMMENT ON COLUMN clips.storage_bytes IS
    'Size of the R2 output object in bytes. Set by the FFmpeg worker on completion. '
    'NULL for clips created before this migration or clips that are not yet ready.';

-- ── 2. Vacuum helper function ────────────────────────────────────────────────
-- Hard-deletes soft-deleted rows that have been in the deleted state for more
-- than 90 days. The 90-day window gives users time to recover accidental deletes
-- via support, and allows audit logs to reference the record IDs.
--
-- Tables covered:
--   - clips         (deleted_at IS NOT NULL)
--   - streams       (deleted_at IS NOT NULL)
--   - destinations  (deleted_at IS NOT NULL)
--
-- Returns a JSON summary of rows deleted per table.
CREATE OR REPLACE FUNCTION vacuum_soft_deleted_rows()
RETURNS jsonb
LANGUAGE plpgsql
SECURITY DEFINER   -- runs as the function owner, not the caller
SET search_path = public
AS $$
DECLARE
    v_clips        INT;
    v_streams      INT;
    v_destinations INT;
    v_cutoff       TIMESTAMPTZ := NOW() - INTERVAL '90 days';
BEGIN
    DELETE FROM clips
    WHERE deleted_at IS NOT NULL
      AND deleted_at < v_cutoff;
    GET DIAGNOSTICS v_clips = ROW_COUNT;

    DELETE FROM streams
    WHERE deleted_at IS NOT NULL
      AND deleted_at < v_cutoff;
    GET DIAGNOSTICS v_streams = ROW_COUNT;

    DELETE FROM destinations
    WHERE deleted_at IS NOT NULL
      AND deleted_at < v_cutoff;
    GET DIAGNOSTICS v_destinations = ROW_COUNT;

    RETURN jsonb_build_object(
        'clips',        v_clips,
        'streams',      v_streams,
        'destinations', v_destinations,
        'cutoff',       v_cutoff
    );
END;
$$;

COMMENT ON FUNCTION vacuum_soft_deleted_rows() IS
    'Hard-deletes soft-deleted rows older than 90 days. '
    'Call nightly from pg_cron or an external scheduler. '
    'Returns a JSONB summary of rows deleted per table.';

-- ── 3. pg_cron schedule (optional — requires pg_cron extension) ──────────────
-- If pg_cron is installed (Supabase managed Postgres includes it), register
-- the nightly job. We use DO $$ ... $$ to make this conditional so the migration
-- does not fail on databases without pg_cron.
DO $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM pg_extension WHERE extname = 'pg_cron'
    ) THEN
        -- Remove any existing schedule with the same name to make this idempotent
        PERFORM cron.unschedule('vacuum-soft-deleted-rows')
        FROM cron.job WHERE jobname = 'vacuum-soft-deleted-rows';

        PERFORM cron.schedule(
            'vacuum-soft-deleted-rows',
            '0 2 * * *',         -- 02:00 UTC daily
            'SELECT vacuum_soft_deleted_rows()'
        );

        RAISE NOTICE 'pg_cron job "vacuum-soft-deleted-rows" scheduled (02:00 UTC daily)';
    ELSE
        RAISE NOTICE 'pg_cron not installed — vacuum_soft_deleted_rows() must be called by an external scheduler';
    END IF;
END;
$$;

-- ── 4. Index to make vacuum queries fast ────────────────────────────────────
-- Without an index, scanning the full table for deleted_at IS NOT NULL would be
-- a sequential scan on large tables. This partial index covers only deleted rows.
CREATE INDEX IF NOT EXISTS
    idx_clips_deleted_at_partial
    ON clips (deleted_at)
    WHERE deleted_at IS NOT NULL;

CREATE INDEX IF NOT EXISTS
    idx_streams_deleted_at_partial
    ON streams (deleted_at)
    WHERE deleted_at IS NOT NULL;

CREATE INDEX IF NOT EXISTS
    idx_destinations_deleted_at_partial
    ON destinations (deleted_at)
    WHERE deleted_at IS NOT NULL;
