-- Migration 013: SRT ingest support + stream key rotation on media nodes
--
-- Adds:
--   • srt_port column on media_nodes (default 8890, MediaMTX SRT default)
--   • srt_ingest_url column on streams (set at stream creation alongside ingest_url)
--
-- SRT ingest URL format: srt://<host>:<srt_port>?streamid=live/<stream_key>
-- RTMP ingest URL format: rtmp://<host>:<rtmp_port>/live/<stream_key>
--
-- Both URLs are revealed once at stream creation, never returned again.
-- rotate-key updates both values simultaneously.

-- ─── 1. Add SRT port to media_nodes ──────────────────────────────────────────

ALTER TABLE media_nodes
    -- SRT ingest port. MediaMTX default is 8890.
    -- Operators may configure a different port; set this column accordingly.
    ADD COLUMN IF NOT EXISTS srt_port INTEGER NOT NULL DEFAULT 8890;

COMMENT ON COLUMN media_nodes.srt_port IS
    'SRT ingest port on this node. MediaMTX default: 8890. '
    'Used to build srt://<host>:<srt_port>?streamid=live/<stream_key>.';

-- ─── 2. Add SRT ingest URL to streams ────────────────────────────────────────

ALTER TABLE streams
    -- Full SRT ingest URL, set at stream creation.
    -- Format: srt://<host>:<srt_port>?streamid=live/<stream_key>
    -- NULL if the assigned node does not support SRT.
    ADD COLUMN IF NOT EXISTS srt_ingest_url TEXT;

COMMENT ON COLUMN streams.srt_ingest_url IS
    'SRT ingest URL for this stream. '
    'Format: srt://<host>:<srt_port>?streamid=live/<stream_key>. '
    'NULL if the node does not support SRT.';

-- ─── 3. Index for SRT-capable node lookup ─────────────────────────────────────
-- Placement scheduler can filter to nodes with SRT support.

CREATE INDEX IF NOT EXISTS media_nodes_srt_port_idx
    ON media_nodes (srt_port)
    WHERE srt_port IS NOT NULL;
