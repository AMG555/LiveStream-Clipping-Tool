-- =============================================================================
-- Migration 024: Fix media_nodes hostname constraint and default
--
-- The media_nodes table originally enforced UNIQUE(hostname) and NOT NULL
-- without a default. When multiple nodes run in local dev or dynamic cloud setups
-- where hostname is not explicitly set during agent registration, this caused
-- duplicate key or null constraint violations.
-- =============================================================================

ALTER TABLE media_nodes DROP CONSTRAINT IF EXISTS media_nodes_hostname_key;
ALTER TABLE media_nodes ALTER COLUMN hostname SET DEFAULT 'localhost';
