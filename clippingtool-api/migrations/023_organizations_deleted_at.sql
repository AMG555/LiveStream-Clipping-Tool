-- Migration 023: Add deleted_at to organizations for soft-delete support
--
-- The organizations service queries `deleted_at IS NULL` when checking
-- slug uniqueness. This column was referenced in code but missing from the
-- initial schema.

ALTER TABLE organizations
    ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;

COMMENT ON COLUMN organizations.deleted_at IS
    'Soft-delete timestamp. NULL = active. Set by DELETE endpoint.';

CREATE INDEX IF NOT EXISTS idx_organizations_deleted_at_partial
    ON organizations (deleted_at)
    WHERE deleted_at IS NOT NULL;
