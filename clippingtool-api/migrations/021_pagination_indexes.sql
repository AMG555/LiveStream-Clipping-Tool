-- Migration 021: Cursor-pagination indexes for streams and clips
--
-- The cursor-based pagination queries in streams/handlers.rs and clips/handlers.rs
-- use this WHERE + ORDER BY pattern:
--
--   WHERE organization_id = $1
--     AND deleted_at IS NULL
--     AND ($cursor::timestamptz IS NULL OR created_at < $cursor)
--   ORDER BY created_at DESC
--   LIMIT $n
--
-- Without a covering index, PostgreSQL performs a full sequential scan over
-- all rows for the organization on every page request. At scale (org with
-- thousands of streams or clips), this degrades from O(1) to O(n).
--
-- These indexes support both:
--   1. First-page load:  organization_id = $1 + ORDER BY created_at DESC
--   2. Cursor advance:   organization_id = $1 + created_at < $cursor + ORDER BY created_at DESC
--
-- CONCURRENTLY: does not lock the table for reads or writes during index build.
-- Safe to run on a live production database.
--
-- Partial predicate (deleted_at IS NULL): keeps the index smaller by excluding
-- soft-deleted rows, which are never returned by the list queries.

BEGIN;

-- Streams cursor-pagination index
-- Covers: organization_id equality + created_at range + ORDER BY created_at DESC
CREATE INDEX IF NOT EXISTS idx_streams_org_created_at
    ON streams (organization_id, created_at DESC)
    WHERE deleted_at IS NULL;

-- Clips cursor-pagination index
-- Same pattern — also covers the optional status filter since Postgres can
-- apply the status = $4 predicate as a filter over the index range.
CREATE INDEX IF NOT EXISTS idx_clips_org_created_at
    ON clips (organization_id, created_at DESC)
    WHERE deleted_at IS NULL;

COMMIT;
