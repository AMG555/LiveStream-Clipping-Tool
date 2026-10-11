-- Migration 014: enable_recording column on streams + port self-report columns
--
-- Adds:
--   • enable_recording BOOLEAN on streams — controls whether MediaMTX records
--     this stream to local NVMe. Referenced in rotate_key_handler and
--     create_stream orchestrator command.
--   • hls_port INTEGER on media_nodes — was missing from migration 007;
--     added alongside rtmp_port, srt_port for completeness.
--
-- Context:
--   rotate_key_handler queries streams.enable_recording to pass it to
--   CreateStreamCommand when registering the new key path on MediaMTX.
--   Without this column the handler fails with "column does not exist".
--
--   The heartbeat handler now accepts rtmp_port, hls_port, srt_port from
--   the agent so port values stay current in the DB without manual updates.

-- ─── 1. Add enable_recording to streams ──────────────────────────────────────

ALTER TABLE streams
    ADD COLUMN IF NOT EXISTS enable_recording BOOLEAN NOT NULL DEFAULT TRUE;

COMMENT ON COLUMN streams.enable_recording IS
    'Whether MediaMTX should record this stream to local NVMe DVR storage. '
    'Defaults to true. Set to false for relay-only or preview streams.';

-- ─── 2. Backfill: all existing streams get recording enabled ──────────────────

UPDATE streams
   SET enable_recording = TRUE
 WHERE enable_recording IS NULL;

-- ─── 3. Add hls_port to media_nodes (was missed in migration 007) ────────────
-- Migration 007 added rtmp_port and srt_port is in 013.
-- hls_port was referenced in orchestrator mod.rs but not added to the table.

ALTER TABLE media_nodes
    ADD COLUMN IF NOT EXISTS hls_port INTEGER NOT NULL DEFAULT 8888;

COMMENT ON COLUMN media_nodes.hls_port IS
    'HLS playback port on this node. MediaMTX default: 8888. '
    'Used to build http://<host>:<hls_port>/live/<stream_key>/index.m3u8.';

-- ─── 4. Add hostname to media_nodes (used in rotate_key_handler) ─────────────
-- rotate_key_handler queries n.hostname from the media_nodes JOIN.
-- If this column does not exist it causes a compile error in sqlx offline mode.

ALTER TABLE media_nodes
    ADD COLUMN IF NOT EXISTS hostname TEXT;

COMMENT ON COLUMN media_nodes.hostname IS
    'Public-facing hostname or IP of this node. Used to build ingest URLs. '
    'If NULL, the API base URL host is used as a fallback.';

-- Backfill: set hostname from name for existing rows
UPDATE media_nodes SET hostname = name WHERE hostname IS NULL;

-- ─── 5. Index for enable_recording queries ────────────────────────────────────

CREATE INDEX IF NOT EXISTS streams_enable_recording_idx
    ON streams (organization_id, enable_recording)
    WHERE deleted_at IS NULL AND enable_recording = TRUE;
