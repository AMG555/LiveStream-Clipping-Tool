-- Migration 019: reconcile_failure_count column on streams
--
-- The reconciler documents that streams failing 3+ consecutive reconciliation
-- attempts are marked 'failed'. This migration adds the counter column that
-- makes that promise real.
--
-- The counter is:
--   • incremented on each reconciliation failure for that stream
--   • reset to 0 on a successful state transition (stopped / live / recovering)
--
-- Idempotent: all statements use IF NOT EXISTS / IF EXISTS guards.

BEGIN;

ALTER TABLE streams
    ADD COLUMN IF NOT EXISTS reconcile_failure_count INTEGER NOT NULL DEFAULT 0;

COMMENT ON COLUMN streams.reconcile_failure_count IS
    'Number of consecutive reconciliation failures. Reset to 0 on any successful '
    'state transition. When this reaches 3 the reconciler marks actual_state = ''failed''.';

-- Partial index so the reconciler can efficiently find streams at the threshold.
CREATE INDEX IF NOT EXISTS idx_streams_reconcile_failure
    ON streams (reconcile_failure_count)
    WHERE deleted_at IS NULL
      AND reconcile_failure_count > 0;

COMMIT;
