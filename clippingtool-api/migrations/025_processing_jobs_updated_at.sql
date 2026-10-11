-- =============================================================================
-- Migration 025: Add updated_at to processing_jobs and consent_records
--
-- The set_updated_at trigger was attached to processing_jobs and consent_records
-- in migration 001, but the updated_at column was omitted in table creation,
-- leading to: error returned from database: record "new" has no field "updated_at"
-- =============================================================================

ALTER TABLE processing_jobs ADD COLUMN IF NOT EXISTS updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW();
ALTER TABLE consent_records ADD COLUMN IF NOT EXISTS updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW();
