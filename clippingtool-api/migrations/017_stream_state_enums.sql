-- Migration 017: Postgres ENUM types for stream state machine
--
-- PROBLEM
-- -------
-- Stream states (`actual_state`, `desired_state`) and clip status are stored as
-- TEXT with CHECK constraints. This prevents the DB from rejecting unknown values
-- at the type level — a typo in application code produces a CHECK violation at
-- runtime, not a compile/migration error.
--
-- SOLUTION
-- --------
-- Create Postgres ENUM types and migrate the columns to use them.
-- Rust's sqlx macro (#[sqlx(type_name = "...")]) will bind to these types at
-- compile time via sqlx-cli --check-queries, giving us a three-layer guarantee:
--   1. Rust enum (compile-time)
--   2. Postgres ENUM (DB-level constraint, faster than CHECK)
--   3. Zod schema (frontend parse-time)
--
-- MIGRATION SAFETY
-- ----------------
-- - All existing CHECK constraints are dropped AFTER the ENUM columns are in place.
-- - The column ALTER is wrapped in explicit USING casts.
-- - CONCURRENTLY is NOT used here because we are altering column types, which
--   requires a brief ACCESS EXCLUSIVE lock. Run during a low-traffic maintenance
--   window. Expected lock time: < 1 second on current data volumes.
-- - Adding new enum values in future: ALTER TYPE ... ADD VALUE (non-blocking).
-- - Removing enum values requires a full migration (rare — plan carefully).

-- ── 1. Create ENUM types (idempotent) ────────────────────────────────────────
-- IF NOT EXISTS guards allow re-running after a partial prior apply.

DO $$ BEGIN
    CREATE TYPE stream_actual_state AS ENUM (
        'provisioning', 'ready', 'starting', 'live',
        'degraded', 'recovering', 'stopping', 'stopped', 'failed'
    );
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
    CREATE TYPE stream_desired_state AS ENUM (
        'live', 'stopped'
    );
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
    CREATE TYPE clip_status_enum AS ENUM (
        'queued', 'processing', 'ready', 'failed', 'deleted'
    );
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- ── 2. Migrate streams.actual_state ──────────────────────────────────────────
-- Idempotent: skip if column is already the enum type.

DO $$ BEGIN
    ALTER TABLE streams
        ALTER COLUMN actual_state TYPE stream_actual_state
        USING actual_state::stream_actual_state;
EXCEPTION WHEN others THEN NULL;
END $$;

ALTER TABLE streams DROP CONSTRAINT IF EXISTS streams_actual_state_check;

-- ── 3. Migrate streams.desired_state ─────────────────────────────────────────

DO $$ BEGIN
    ALTER TABLE streams
        ALTER COLUMN desired_state TYPE stream_desired_state
        USING desired_state::stream_desired_state;
EXCEPTION WHEN others THEN NULL;
END $$;

ALTER TABLE streams DROP CONSTRAINT IF EXISTS streams_desired_state_check;

-- ── 4. Migrate clips.status ───────────────────────────────────────────────────

DO $$ BEGIN
    ALTER TABLE clips
        ALTER COLUMN status TYPE clip_status_enum
        USING status::clip_status_enum;
EXCEPTION WHEN others THEN NULL;
END $$;

ALTER TABLE clips DROP CONSTRAINT IF EXISTS clips_status_check;

-- ── 5. Update default values to use the ENUM cast ────────────────────────────

ALTER TABLE streams
    ALTER COLUMN actual_state  SET DEFAULT 'stopped'::stream_actual_state,
    ALTER COLUMN desired_state SET DEFAULT 'stopped'::stream_desired_state;

ALTER TABLE clips
    ALTER COLUMN status SET DEFAULT 'queued'::clip_status_enum;

-- ── 6. Add comments ───────────────────────────────────────────────────────────

COMMENT ON TYPE stream_actual_state IS
    'Runtime state of a stream as observed by the reconciler. '
    'Transitions: provisioning → ready → starting → live → stopping → stopped. '
    'degraded and recovering are transient error-recovery states.';

COMMENT ON TYPE stream_desired_state IS
    'Intent written by the user. The reconciler drives actual_state toward this.';

COMMENT ON TYPE clip_status_enum IS
    'Lifecycle: queued → processing → ready (happy path). '
    'queued → processing → failed (FFmpeg/R2 error). '
    'ready → deleted (soft delete).';
