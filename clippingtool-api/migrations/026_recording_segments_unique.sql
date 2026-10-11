-- 026_recording_segments_unique.sql
-- Deduplicate existing rows in recording_segments and enforce unique constraint
-- on (stream_id, storage_path) to prevent duplicate segments when media-agent rescans.

DELETE FROM recording_segments a
USING recording_segments b
WHERE a.ctid < b.ctid
  AND a.stream_id = b.stream_id
  AND a.storage_path = b.storage_path;

CREATE UNIQUE INDEX IF NOT EXISTS idx_recording_segments_stream_path
  ON recording_segments (stream_id, storage_path);
