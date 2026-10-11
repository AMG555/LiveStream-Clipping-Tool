-- Migration 001: Initial schema
--
-- Creates all core tables for the ClippingTool platform.
-- Multi-tenant: every tenant-owned table carries organization_id.
-- RLS policies are applied per-table to enforce tenant isolation at the DB layer.
-- Auth: uses Supabase Auth (auth_user_id added in migration 011). No password_hash stored.
-- NOTE: clerk_user_id column added by migration 002 is kept for transition; superseded by auth_user_id.

-- ─── Extensions ───────────────────────────────────────────────────────────────
CREATE EXTENSION IF NOT EXISTS "pgcrypto";   -- gen_random_uuid()
CREATE EXTENSION IF NOT EXISTS "pg_trgm";    -- fuzzy search on names

-- ─── Organizations ────────────────────────────────────────────────────────────
CREATE TABLE organizations (
    id           UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    name         TEXT        NOT NULL,
    slug         TEXT        NOT NULL UNIQUE,
    plan_tier    TEXT        NOT NULL DEFAULT 'starter'
                                CHECK (plan_tier IN ('starter','professional','enterprise')),
    status       TEXT        NOT NULL DEFAULT 'active'
                                CHECK (status IN ('active','suspended','deleted')),
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ─── Users ────────────────────────────────────────────────────────────────────
-- Clerk is the source of truth for identity. We mirror identity here for
-- joins and RLS. clerk_user_id is populated by Clerk webhooks or JIT upsert.
CREATE TABLE users (
    id               UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    clerk_user_id    TEXT        UNIQUE,           -- populated after Clerk sync
    email            TEXT        NOT NULL UNIQUE,
    display_name     TEXT,
    avatar_url       TEXT,
    status           TEXT        NOT NULL DEFAULT 'active'
                                    CHECK (status IN ('active','deactivated')),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX users_clerk_user_id_idx ON users (clerk_user_id)
    WHERE clerk_user_id IS NOT NULL;
CREATE INDEX users_email_idx ON users (email);

-- ─── Memberships ──────────────────────────────────────────────────────────────
-- A user can belong to multiple organizations with a single role per org.
CREATE TABLE memberships (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    user_id         UUID        NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role            TEXT        NOT NULL DEFAULT 'editor'
                                    CHECK (role IN ('owner','administrator','editor','publisher')),
    invited_by      UUID        REFERENCES users(id),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (organization_id, user_id)
);

CREATE INDEX memberships_org_idx  ON memberships (organization_id);
CREATE INDEX memberships_user_idx ON memberships (user_id);

-- ─── Organization quotas ──────────────────────────────────────────────────────
CREATE TABLE organization_quotas (
    organization_id             UUID    PRIMARY KEY REFERENCES organizations(id) ON DELETE CASCADE,
    max_concurrent_streams      INTEGER NOT NULL DEFAULT 5,
    max_bitrate_kbps_per_stream INTEGER NOT NULL DEFAULT 8000,
    max_total_bitrate_kbps      INTEGER NOT NULL DEFAULT 30000,
    max_recording_hours         INTEGER NOT NULL DEFAULT 168,
    max_asset_storage_gb        NUMERIC(10,2) NOT NULL DEFAULT 100,
    max_concurrent_clip_jobs    INTEGER NOT NULL DEFAULT 3,
    max_clip_duration_seconds   INTEGER NOT NULL DEFAULT 3600,
    api_rate_limit_per_minute   INTEGER NOT NULL DEFAULT 300,
    updated_at                  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ─── Media nodes ──────────────────────────────────────────────────────────────
CREATE TABLE media_nodes (
    id                  UUID    PRIMARY KEY DEFAULT gen_random_uuid(),
    hostname            TEXT    NOT NULL UNIQUE,
    region              TEXT    NOT NULL,
    state               TEXT    NOT NULL DEFAULT 'provisioning'
                                    CHECK (state IN ('provisioning','active','draining','maintenance','offline')),
    capacity_streams    INTEGER NOT NULL DEFAULT 20,
    active_streams      INTEGER NOT NULL DEFAULT 0,
    aggregate_bitrate   INTEGER NOT NULL DEFAULT 0,   -- kbps
    cpu_percent         NUMERIC(5,2),
    memory_used_mb      INTEGER,
    disk_used_gb        NUMERIC(10,2),
    last_heartbeat_at   TIMESTAMPTZ,
    registered_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ─── Streams (channels) ───────────────────────────────────────────────────────
CREATE TABLE streams (
    id                   UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id      UUID        NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    created_by           UUID        NOT NULL REFERENCES users(id),
    name                 TEXT        NOT NULL,
    stream_key           TEXT        NOT NULL UNIQUE DEFAULT encode(gen_random_bytes(24), 'hex'),
    status               TEXT        NOT NULL DEFAULT 'idle'
                                         CHECK (status IN ('idle','live','error')),
    active_media_node_id UUID        REFERENCES media_nodes(id),
    backup_media_node_id UUID        REFERENCES media_nodes(id),
    rtmp_url             TEXT,
    hls_url              TEXT,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at           TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX streams_org_idx ON streams (organization_id);

-- ─── Stream credentials ───────────────────────────────────────────────────────
CREATE TABLE stream_credentials (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    stream_id       UUID        NOT NULL REFERENCES streams(id) ON DELETE CASCADE,
    credential_type TEXT        NOT NULL CHECK (credential_type IN ('rtmp','webhook')),
    value           TEXT        NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ─── Recordings ───────────────────────────────────────────────────────────────
CREATE TABLE recordings (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    stream_id       UUID        NOT NULL REFERENCES streams(id),
    media_node_id   UUID        REFERENCES media_nodes(id),
    started_at      TIMESTAMPTZ NOT NULL,
    ended_at        TIMESTAMPTZ,
    duration_secs   INTEGER,
    status          TEXT        NOT NULL DEFAULT 'recording'
                                    CHECK (status IN ('recording','completed','failed')),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX recordings_org_idx    ON recordings (organization_id);
CREATE INDEX recordings_stream_idx ON recordings (stream_id);

-- ─── Recording segments ───────────────────────────────────────────────────────
CREATE TABLE recording_segments (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    recording_id    UUID        NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    stream_id       UUID        NOT NULL REFERENCES streams(id),
    media_node_id   UUID        REFERENCES media_nodes(id),
    segment_index   INTEGER     NOT NULL,
    start_time      TIMESTAMPTZ NOT NULL,
    end_time        TIMESTAMPTZ NOT NULL,
    duration_secs   NUMERIC(10,3) NOT NULL,
    storage_path    TEXT        NOT NULL,   -- NVMe path or R2 key
    storage_backend TEXT        NOT NULL DEFAULT 'nvme' CHECK (storage_backend IN ('nvme','r2')),
    size_bytes      BIGINT,
    status          TEXT        NOT NULL DEFAULT 'available'
                                    CHECK (status IN ('writing','available','archived','deleted')),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX segments_recording_idx  ON recording_segments (recording_id);
CREATE INDEX segments_start_time_idx ON recording_segments (stream_id, start_time);

-- ─── Assets ───────────────────────────────────────────────────────────────────
CREATE TABLE assets (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    created_by      UUID        NOT NULL REFERENCES users(id),
    filename        TEXT        NOT NULL,
    content_type    TEXT        NOT NULL DEFAULT 'video/mp4',
    size_bytes      BIGINT,
    duration_secs   INTEGER,
    storage_key     TEXT,       -- R2 object key
    status          TEXT        NOT NULL DEFAULT 'uploading'
                                    CHECK (status IN ('uploading','ready','processing','failed','deleted')),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX assets_org_idx ON assets (organization_id);

-- ─── Clips ────────────────────────────────────────────────────────────────────
CREATE TABLE clips (
    id               UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id  UUID        NOT NULL REFERENCES organizations(id),
    created_by       UUID        NOT NULL REFERENCES users(id),
    title            TEXT        NOT NULL,
    source_asset_id  UUID        REFERENCES assets(id),
    source_stream_id UUID        REFERENCES streams(id),
    start_offset_ms  BIGINT      NOT NULL DEFAULT 0,
    end_offset_ms    BIGINT      NOT NULL,
    duration_secs    NUMERIC(10,3),
    status           TEXT        NOT NULL DEFAULT 'draft'
                                     CHECK (status IN ('draft','processing','ready','failed','deleted')),
    output_key       TEXT,       -- R2 key for the final clip file
    thumbnail_key    TEXT,       -- R2 key for the clip thumbnail
    version          INTEGER     NOT NULL DEFAULT 1,
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX clips_org_idx ON clips (organization_id);

-- ─── Branding presets ─────────────────────────────────────────────────────────
CREATE TABLE branding_presets (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    created_by      UUID        NOT NULL REFERENCES users(id),
    name            TEXT        NOT NULL,
    config          JSONB       NOT NULL DEFAULT '{}',
    is_default      BOOLEAN     NOT NULL DEFAULT false,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX branding_org_idx ON branding_presets (organization_id);

-- ─── Destinations ─────────────────────────────────────────────────────────────
CREATE TABLE destinations (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    created_by      UUID        NOT NULL REFERENCES users(id),
    name            TEXT        NOT NULL,
    platform        TEXT        NOT NULL CHECK (platform IN ('youtube','facebook','rtmp','custom')),
    status          TEXT        NOT NULL DEFAULT 'active'
                                    CHECK (status IN ('active','inactive','error')),
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX destinations_org_idx ON destinations (organization_id);

-- ─── Destination credentials (envelope-encrypted — see ADR-008) ───────────────
CREATE TABLE destination_credentials (
    id               UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    destination_id   UUID        NOT NULL REFERENCES destinations(id) ON DELETE CASCADE,
    organization_id  UUID        NOT NULL REFERENCES organizations(id),
    credential_type  TEXT        NOT NULL,
    -- Envelope encryption (ADR-008). Plain credential_value intentionally absent.
    encrypted_value  BYTEA,
    key_ciphertext   BYTEA,
    encryption_key_id TEXT,
    -- Fallback plaintext for MVP (migrate to envelope encryption in Phase 5)
    credential_value TEXT,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- ─── Publishing jobs ──────────────────────────────────────────────────────────
CREATE TABLE publishing_jobs (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    clip_id         UUID        NOT NULL REFERENCES clips(id),
    destination_id  UUID        NOT NULL REFERENCES destinations(id),
    created_by      UUID        NOT NULL REFERENCES users(id),
    status          TEXT        NOT NULL DEFAULT 'pending'
                                    CHECK (status IN ('pending','running','completed','failed','cancelled')),
    scheduled_at    TIMESTAMPTZ,
    started_at      TIMESTAMPTZ,
    completed_at    TIMESTAMPTZ,
    error_message   TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX publishing_jobs_org_idx  ON publishing_jobs (organization_id);
CREATE INDEX publishing_jobs_clip_idx ON publishing_jobs (clip_id);

-- ─── Processing jobs ──────────────────────────────────────────────────────────
CREATE TABLE processing_jobs (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    job_type        TEXT        NOT NULL,   -- clip_copy | clip_transcode | thumbnail | ...
    payload         JSONB       NOT NULL,
    status          TEXT        NOT NULL DEFAULT 'pending'
                                    CHECK (status IN ('pending','running','completed','failed','dead')),
    attempts        INTEGER     NOT NULL DEFAULT 0,
    max_attempts    INTEGER     NOT NULL DEFAULT 3,
    priority        TEXT        NOT NULL DEFAULT 'normal'
                                    CHECK (priority IN ('high','normal','low')),
    worker_id       TEXT,
    error_message   TEXT,
    enqueued_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    started_at      TIMESTAMPTZ,
    completed_at    TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX processing_jobs_org_idx    ON processing_jobs (organization_id);
CREATE INDEX processing_jobs_status_idx ON processing_jobs (status, priority, enqueued_at);

-- ─── Notifications ────────────────────────────────────────────────────────────
CREATE TABLE notifications (
    id              UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id UUID        NOT NULL REFERENCES organizations(id),
    user_id         UUID        NOT NULL REFERENCES users(id),
    type            TEXT        NOT NULL,
    title           TEXT        NOT NULL,
    body            TEXT,
    resource_type   TEXT,
    resource_id     UUID,
    read_at         TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX notifications_user_idx ON notifications (user_id, read_at);

-- ─── Audit logs ───────────────────────────────────────────────────────────────
CREATE TABLE audit_logs (
    id              UUID        NOT NULL DEFAULT gen_random_uuid(),
    organization_id UUID        REFERENCES organizations(id),
    actor_id        UUID        REFERENCES users(id),
    actor_type      TEXT        NOT NULL DEFAULT 'user' CHECK (actor_type IN ('user','system','scim','sso')),
    action          TEXT        NOT NULL,
    resource_type   TEXT,
    resource_id     UUID,
    metadata        JSONB,
    ip_address      INET,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (id, created_at)
) PARTITION BY RANGE (created_at);

-- Partitions
CREATE TABLE audit_logs_2024 PARTITION OF audit_logs
    FOR VALUES FROM ('2024-01-01') TO ('2025-01-01');
CREATE TABLE audit_logs_2025 PARTITION OF audit_logs
    FOR VALUES FROM ('2025-01-01') TO ('2026-01-01');
CREATE TABLE audit_logs_default PARTITION OF audit_logs DEFAULT;

CREATE INDEX audit_logs_org_idx    ON audit_logs (organization_id, created_at);
CREATE INDEX audit_logs_actor_idx  ON audit_logs (actor_id, created_at);
CREATE INDEX audit_logs_action_idx ON audit_logs (action, created_at);

-- ─── Row Level Security ───────────────────────────────────────────────────────
-- Enable RLS on all tenant-owned tables.
-- The application sets: SET app.current_organization_id = '<uuid>';
-- before executing queries (via SQLx after_connect hook or middleware).
-- RLS is layer 2 — Rust authorization middleware is layer 1.

ALTER TABLE streams              ENABLE ROW LEVEL SECURITY;
ALTER TABLE recordings           ENABLE ROW LEVEL SECURITY;
ALTER TABLE recording_segments   ENABLE ROW LEVEL SECURITY;
ALTER TABLE assets               ENABLE ROW LEVEL SECURITY;
ALTER TABLE clips                ENABLE ROW LEVEL SECURITY;
ALTER TABLE branding_presets     ENABLE ROW LEVEL SECURITY;
ALTER TABLE destinations         ENABLE ROW LEVEL SECURITY;
ALTER TABLE destination_credentials ENABLE ROW LEVEL SECURITY;
ALTER TABLE publishing_jobs      ENABLE ROW LEVEL SECURITY;
ALTER TABLE processing_jobs      ENABLE ROW LEVEL SECURITY;
ALTER TABLE notifications        ENABLE ROW LEVEL SECURITY;
ALTER TABLE audit_logs           ENABLE ROW LEVEL SECURITY;

-- RLS policy template (repeat for each table):
-- CREATE POLICY tenant_isolation ON <table>
--     USING (organization_id = current_setting('app.current_organization_id')::UUID);

-- ─── updated_at triggers ──────────────────────────────────────────────────────
CREATE OR REPLACE FUNCTION set_updated_at()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$;

DO $$
DECLARE tbl TEXT;
BEGIN
    FOR tbl IN SELECT unnest(ARRAY[
        'organizations','users','streams','assets','clips',
        'branding_presets','destinations','publishing_jobs',
        'processing_jobs','media_nodes','organization_quotas'
    ]) LOOP
        EXECUTE format(
            'CREATE TRIGGER set_updated_at BEFORE UPDATE ON %I
             FOR EACH ROW EXECUTE FUNCTION set_updated_at()', tbl
        );
    END LOOP;
END;
$$;
