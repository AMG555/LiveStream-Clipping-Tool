-- Migration 006: Role-based access control enforcement helpers
--
-- Adds:
--   1. `deleted_at` columns to tables that use soft-delete but were missing it.
--   2. `app_current_user_role()` — PostgreSQL helper for RLS-aware role checks.
--   3. Tightened RLS policies for streams/clips/destinations/publishing using roles.
--   4. `invite_member` and `remove_member` guards at DB level.
--
-- Role hierarchy:
--   owner > administrator > editor > publisher
--
-- Design choice: Rust handlers enforce roles in application code (layer 1).
-- PostgreSQL role helpers are layer 2 — defense-in-depth only.

-- ─── Add missing deleted_at columns ──────────────────────────────────────────
-- The handlers reference deleted_at but it was not in the initial schema.

ALTER TABLE streams       ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;
ALTER TABLE clips         ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;
ALTER TABLE destinations  ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;
ALTER TABLE assets        ADD COLUMN IF NOT EXISTS deleted_at TIMESTAMPTZ;

CREATE INDEX IF NOT EXISTS streams_deleted_idx     ON streams      (organization_id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS clips_deleted_idx       ON clips        (organization_id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS destinations_deleted_idx ON destinations (organization_id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS assets_deleted_idx      ON assets       (organization_id) WHERE deleted_at IS NULL;

-- ─── Add missing columns to destinations ─────────────────────────────────────
-- The handler inserts rtmp_url and stream_key_encrypted but initial schema had credential_value.
ALTER TABLE destinations ADD COLUMN IF NOT EXISTS rtmp_url              TEXT;
ALTER TABLE destinations ADD COLUMN IF NOT EXISTS stream_key_encrypted  TEXT;

-- ─── Add missing status value to streams ─────────────────────────────────────
-- Handler inserts status='inactive' but schema CHECK only allows idle/live/error.
ALTER TABLE streams DROP CONSTRAINT IF EXISTS streams_status_check;
ALTER TABLE streams ADD CONSTRAINT streams_status_check
    CHECK (status IN ('inactive','idle','live','error','deleted'));

-- ─── Add missing status value to publishing_jobs ─────────────────────────────
-- Handler inserts status='queued' but schema CHECK only allows pending/running/...
ALTER TABLE publishing_jobs DROP CONSTRAINT IF EXISTS publishing_jobs_status_check;
ALTER TABLE publishing_jobs ADD CONSTRAINT publishing_jobs_status_check
    CHECK (status IN ('queued','pending','running','completed','failed','cancelled'));

-- ─── Helper: get role of current user in current org ─────────────────────────
-- Returns NULL if the user has no membership in the current org.
-- Used for role-gated RLS policies.
CREATE OR REPLACE FUNCTION app_current_user_role() RETURNS TEXT
    LANGUAGE sql STABLE
AS $$
    SELECT m.role
    FROM   memberships m
    WHERE  m.organization_id = app_current_org_id()
      AND  m.user_id         = app_current_user_id()
    LIMIT 1;
$$;

-- ─── Helper: is user at least a given role? ───────────────────────────────────
-- Role hierarchy: owner > administrator > editor > publisher
-- Usage: app_user_has_role('administrator') returns true for owner and administrator.
CREATE OR REPLACE FUNCTION app_user_has_role(min_role TEXT) RETURNS BOOLEAN
    LANGUAGE sql STABLE
AS $$
    SELECT CASE min_role
        WHEN 'publisher'     THEN app_current_user_role() IN ('owner','administrator','editor','publisher')
        WHEN 'editor'        THEN app_current_user_role() IN ('owner','administrator','editor')
        WHEN 'administrator' THEN app_current_user_role() IN ('owner','administrator')
        WHEN 'owner'         THEN app_current_user_role() = 'owner'
        ELSE false
    END;
$$;

-- ─── Tighten streams RLS: only admin/owner may INSERT or DELETE ───────────────
DROP POLICY IF EXISTS streams_tenant ON streams;

-- Readers (all roles): can see org streams
CREATE POLICY streams_select ON streams
    FOR SELECT
    USING (organization_id = app_current_org_id());

-- Writers (admin+): can create / modify / delete streams
CREATE POLICY streams_write ON streams
    FOR INSERT
    WITH CHECK (
        organization_id = app_current_org_id()
        AND app_user_has_role('administrator')
    );

CREATE POLICY streams_update ON streams
    FOR UPDATE
    USING  (organization_id = app_current_org_id() AND app_user_has_role('administrator'))
    WITH CHECK (organization_id = app_current_org_id());

CREATE POLICY streams_delete ON streams
    FOR DELETE
    USING (organization_id = app_current_org_id() AND app_user_has_role('administrator'));

-- ─── Tighten clips RLS ────────────────────────────────────────────────────────
DROP POLICY IF EXISTS clips_tenant ON clips;

CREATE POLICY clips_select ON clips
    FOR SELECT
    USING (organization_id = app_current_org_id());

CREATE POLICY clips_insert ON clips
    FOR INSERT
    WITH CHECK (
        organization_id = app_current_org_id()
        AND app_user_has_role('editor')   -- editor, administrator, owner
    );

CREATE POLICY clips_update ON clips
    FOR UPDATE
    USING  (organization_id = app_current_org_id() AND app_user_has_role('editor'))
    WITH CHECK (organization_id = app_current_org_id());

CREATE POLICY clips_delete ON clips
    FOR DELETE
    USING (organization_id = app_current_org_id() AND app_user_has_role('administrator'));

-- ─── Tighten destinations RLS ─────────────────────────────────────────────────
DROP POLICY IF EXISTS destinations_tenant ON destinations;

CREATE POLICY destinations_select ON destinations
    FOR SELECT
    USING (organization_id = app_current_org_id());

CREATE POLICY destinations_write ON destinations
    FOR INSERT
    WITH CHECK (
        organization_id = app_current_org_id()
        AND app_user_has_role('administrator')
    );

CREATE POLICY destinations_update ON destinations
    FOR UPDATE
    USING  (organization_id = app_current_org_id() AND app_user_has_role('administrator'))
    WITH CHECK (organization_id = app_current_org_id());

CREATE POLICY destinations_delete ON destinations
    FOR DELETE
    USING (organization_id = app_current_org_id() AND app_user_has_role('administrator'));

-- ─── Tighten publishing_jobs RLS ─────────────────────────────────────────────
DROP POLICY IF EXISTS publishing_jobs_tenant ON publishing_jobs;

CREATE POLICY publishing_jobs_select ON publishing_jobs
    FOR SELECT
    USING (organization_id = app_current_org_id());

-- publisher role can create publishing jobs (plus editor/admin/owner)
CREATE POLICY publishing_jobs_insert ON publishing_jobs
    FOR INSERT
    WITH CHECK (
        organization_id = app_current_org_id()
        AND app_user_has_role('publisher')   -- publisher, editor, administrator, owner
    );

CREATE POLICY publishing_jobs_update ON publishing_jobs
    FOR UPDATE
    USING  (organization_id = app_current_org_id() AND app_user_has_role('administrator'))
    WITH CHECK (organization_id = app_current_org_id());

-- ─── Tighten assets RLS ───────────────────────────────────────────────────────
DROP POLICY IF EXISTS assets_tenant ON assets;

CREATE POLICY assets_select ON assets
    FOR SELECT
    USING (organization_id = app_current_org_id());

-- editors and above may upload
CREATE POLICY assets_insert ON assets
    FOR INSERT
    WITH CHECK (
        organization_id = app_current_org_id()
        AND app_user_has_role('editor')
    );

CREATE POLICY assets_update ON assets
    FOR UPDATE
    USING  (organization_id = app_current_org_id() AND app_user_has_role('editor'))
    WITH CHECK (organization_id = app_current_org_id());

CREATE POLICY assets_delete ON assets
    FOR DELETE
    USING (organization_id = app_current_org_id() AND app_user_has_role('administrator'));

-- ─── Memberships: only admin+ may invite, only owner may remove/change roles ──
-- Note: the existing policy allows all members to SELECT memberships (needed to
-- list org members). Tighten INSERT/UPDATE/DELETE.

DROP POLICY IF EXISTS memberships_tenant ON memberships;

CREATE POLICY memberships_select ON memberships
    FOR SELECT
    USING (organization_id = app_current_org_id());

-- Only admin/owner may invite (INSERT)
CREATE POLICY memberships_invite ON memberships
    FOR INSERT
    WITH CHECK (
        organization_id = app_current_org_id()
        AND app_user_has_role('administrator')
        -- Prevent privilege escalation: no-one may grant a role higher than their own
        AND CASE role
            WHEN 'owner'         THEN app_current_user_role() = 'owner'
            WHEN 'administrator' THEN app_current_user_role() IN ('owner','administrator')
            ELSE true
        END
    );

-- Only owner may change roles or remove members
CREATE POLICY memberships_update ON memberships
    FOR UPDATE
    USING  (organization_id = app_current_org_id() AND app_current_user_role() = 'owner')
    WITH CHECK (organization_id = app_current_org_id());

CREATE POLICY memberships_remove ON memberships
    FOR DELETE
    USING (
        organization_id = app_current_org_id()
        AND (
            -- Owner can remove anyone
            app_current_user_role() = 'owner'
            -- Or you can remove yourself
            OR user_id = app_current_user_id()
        )
    );

-- ─── Verification query ───────────────────────────────────────────────────────
-- SELECT tablename, policyname, cmd
-- FROM pg_policies WHERE schemaname = 'public'
-- ORDER BY tablename, policyname;
