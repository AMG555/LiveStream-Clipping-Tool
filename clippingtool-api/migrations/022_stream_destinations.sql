-- Migration 022: stream_destinations join table + platform constraint fix
--
-- Adds the join table that links streams to their restream destinations.
-- Also fixes the destinations.platform CHECK constraint to include 'rtmp_custom'
-- (the frontend submits this value; the old constraint only allowed 'rtmp').

-- 1. Fix the platform CHECK constraint
ALTER TABLE destinations
  DROP CONSTRAINT IF EXISTS destinations_platform_check;

ALTER TABLE destinations
  ADD CONSTRAINT destinations_platform_check
  CHECK (platform IN ('youtube', 'facebook', 'twitch', 'rtmp', 'rtmp_custom', 'custom'));

-- 2. Create stream_destinations join table
CREATE TABLE IF NOT EXISTS stream_destinations (
  id             uuid        PRIMARY KEY DEFAULT gen_random_uuid(),
  stream_id      uuid        NOT NULL REFERENCES streams(id)      ON DELETE CASCADE,
  destination_id uuid        NOT NULL REFERENCES destinations(id) ON DELETE CASCADE,
  enabled        boolean     NOT NULL DEFAULT true,
  created_at     timestamptz NOT NULL DEFAULT now(),
  UNIQUE (stream_id, destination_id)
);

-- Index for fast lookups when a stream goes live
CREATE INDEX IF NOT EXISTS stream_destinations_stream_id_idx
  ON stream_destinations (stream_id)
  WHERE enabled = true;
