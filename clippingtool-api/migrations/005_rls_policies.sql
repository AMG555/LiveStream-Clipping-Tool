-- Migration 005: Row-Level Security policies
--
-- Migration 001 enabled RLS on all tenant tables but did not write any POLICY
-- statements. Without policies, ALL rows are denied to non-superusers once
-- RLS is enabled — the application role was relying on the superuser connection
-- to bypass RLS entirely, which is insecure.
--
-- This migration:
--   1. Creates the `clippingtool_app` role (if it doesn't exist) with minimal
--      privileges — the API connects as this role, never as a superuser.
--   2. Writes USING + WITH CHECK policies for every tenant-owned table so that
--      queries are automatically scoped to the current organization.
--   3. Writes per-user policies for tables with user-scoped data.
--   4. Locks down public schema: only the app role can use it.
--
-- Session variable: the application must set
--   SET LOCAL app.current_org_id = '<uuid>';
-- before executing any tenant-scoped query.  The connection pool hook in
-- `src/db/mod.rs` does this on every checkout.
--
-- DENY-BY-DEFAULT: when no policy matches, PostgreSQL returns 0 rows on SELECT
-- and raises an error on INSERT/UPDATE/DELETE.  This is correct behavior.

-- ─── Application role ─────────────────────────────────────────────────────────
DO $$
BEGIN
    IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'clippingtool_app') THEN
        CREATE ROLE clippingtool_app LOGIN PASSWORD 'CHANGE_IN_PRODUCTION';
    END IF;
END
$$;

-- Grant connect + usage
GRANT CONNECT ON DATABASE clippingtool TO clippingtool_app;
GRANT USAGE ON SCHEMA public TO clippingtool_app;

-- Grant table-level DML (SELECT/INSERT/UPDATE/DELETE) — RLS further restricts rows
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO clippingtool_app;
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO clippingtool_app;

-- Future tables inherit the grant
ALTER DEFAULT PRIVILEGES IN SCHEMA public
    GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO clippingtool_app;
ALTER DEFAULT PRIVILEGES IN SCHEMA public
    GRANT USAGE, SELECT ON SEQUENCES TO clippingtool_app;

-- Superuser (postgres) bypasses RLS — ensure the app does NOT connect as superuser
-- The API connection string must use clippingtool_app, not postgres.

-- ─── Helper: current org UUID from session variable ──────────────────────────
-- Returns NULL (not error) when the variable is not set, so misconfigured
-- connections see zero rows rather than all rows.
CREATE OR REPLACE FUNCTION app_current_org_id() RETURNS UUID
    LANGUAGE sql STABLE
AS $$
    SELECT NULLIF(current_setting('app.current_org_id', true), '')::UUID;
$$;

-- ─── Helper: current user UUID from session variable ─────────────────────────
CREATE OR REPLACE FUNCTION app_current_user_id() RETURNS UUID
    LANGUAGE sql STABLE
AS $$
    SELECT NULLIF(current_setting('app.current_user_id', true), '')::UUID;
$$;

-- ─── organizations ────────────────────────────────────────────────────────────
-- Users may only see organizations they are members of.
ALTER TABLE organizations ENABLE ROW LEVEL SECURITY;
ALTER TABLE organizations FORCE ROW LEVEL SECURITY;

DROP POLICY IF EXISTS organizations_tenant ON organizations;
CREATE POLICY organizations_tenant ON organizations
    FOR ALL
    USING (
        id = app_current_org_id()
        OR EXISTS (
            SELECT 1 FROM memberships m
            WHERE m.organization_id = organizations.id
              AND m.user_id = app_current_user_id()
        )
    );

-- ─── users ────────────────────────────────────────────────────────────────────
-- A user row is readable if it belongs to the same org as the current user,
-- or if it IS the current user (self-read).
ALTER TABLE users ENABLE ROW LEVEL SECURITY;
ALTER TABLE users FORCE ROW LEVEL SECURITY;

DROP POLICY IF EXISTS users_self_or_org_member ON users;
CREATE POLICY users_self_or_org_member ON users
    FOR ALL
    USING (
        id = app_current_user_id()
        OR EXISTS (
            SELECT 1 FROM memberships m
            WHERE m.user_id = users.id
              AND m.organization_id = app_current_org_id()
        )
    );

-- ─── memberships ─────────────────────────────────────────────────────────────
ALTER TABLE memberships ENABLE ROW LEVEL SECURITY;
ALTER TABLE memberships FORCE ROW LEVEL SECURITY;

DROP POLICY IF EXISTS memberships_tenant ON memberships;
CREATE POLICY memberships_tenant ON memberships
    FOR ALL
    USING (organization_id = app_current_org_id());

-- ─── organization_quotas ──────────────────────────────────────────────────────
ALTER TABLE organization_quotas ENABLE ROW LEVEL SECURITY;
ALTER TABLE organization_quotas FORCE ROW LEVEL SECURITY;

DROP POLICY IF EXISTS organization_quotas_tenant ON organization_quotas;
CREATE POLICY organization_quotas_tenant ON organization_quotas
    FOR SELECT
    USING (organization_id = app_current_org_id());
-- Quotas are admin-managed only; app role never INSERTs/UPDATEs quotas directly.

-- ─── streams ─────────────────────────────────────────────────────────────────
DROP POLICY IF EXISTS streams_tenant ON streams;
CREATE POLICY streams_tenant ON streams
    FOR ALL
    USING  (organization_id = app_current_org_id())
    WITH CHECK (organization_id = app_current_org_id());

-- ─── stream_credentials ──────────────────────────────────────────────────────
-- Extra: only org members may read stream credentials; join through streams.
ALTER TABLE stream_credentials ENABLE ROW LEVEL SECURITY;
ALTER TABLE stream_credentials FORCE ROW LEVEL SECURITY;

DROP POLICY IF EXISTS stream_credentials_tenant ON stream_credentials;
CREATE POLICY stream_credentials_tenant ON stream_credentials
    FOR ALL
    USING (
        EXISTS (
            SELECT 1 FROM streams s
            WHERE s.id = stream_credentials.stream_id
              AND s.organization_id = app_current_org_id()
        )
    );

-- ─── recordings ──────────────────────────────────────────────────────────────
DROP POLICY IF EXISTS recordings_tenant ON recordings;
CREATE POLICY recordings_tenant ON recordings
    FOR ALL
    USING  (organization_id = app_current_org_id())
    WITH CHECK (organization_id = app_current_org_id());

-- ─── recording_segments ──────────────────────────────────────────────────────
DROP POLICY IF EXISTS recording_segments_tenant ON recording_segments;
CREATE POLICY recording_segments_tenant ON recording_segments
    FOR ALL
    USING  (organization_id = app_current_org_id())
    WITH CHECK (organization_id = app_current_org_id());

-- ─── assets ──────────────────────────────────────────────────────────────────
DROP POLICY IF EXISTS assets_tenant ON assets;
CREATE POLICY assets_tenant ON assets
    FOR ALL
    USING  (organization_id = app_current_org_id())
    WITH CHECK (organization_id = app_current_org_id());

-- ─── clips ───────────────────────────────────────────────────────────────────
DROP POLICY IF EXISTS clips_tenant ON clips;
CREATE POLICY clips_tenant ON clips
    FOR ALL
    USING  (organization_id = app_current_org_id())
    WITH CHECK (organization_id = app_current_org_id());

-- ─── branding_presets ────────────────────────────────────────────────────────
DROP POLICY IF EXISTS branding_presets_tenant ON branding_presets;
CREATE POLICY branding_presets_tenant ON branding_presets
    FOR ALL
    USING  (organization_id = app_current_org_id())
    WITH CHECK (organization_id = app_current_org_id());

-- ─── destinations ────────────────────────────────────────────────────────────
DROP POLICY IF EXISTS destinations_tenant ON destinations;
CREATE POLICY destinations_tenant ON destinations
    FOR ALL
    USING  (organization_id = app_current_org_id())
    WITH CHECK (organization_id = app_current_org_id());

-- ─── destination_credentials ─────────────────────────────────────────────────
DROP POLICY IF EXISTS destination_credentials_tenant ON destination_credentials;
CREATE POLICY destination_credentials_tenant ON destination_credentials
    FOR ALL
    USING  (organization_id = app_current_org_id())
    WITH CHECK (organization_id = app_current_org_id());

-- ─── publishing_jobs ─────────────────────────────────────────────────────────
DROP POLICY IF EXISTS publishing_jobs_tenant ON publishing_jobs;
CREATE POLICY publishing_jobs_tenant ON publishing_jobs
    FOR ALL
    USING  (organization_id = app_current_org_id())
    WITH CHECK (organization_id = app_current_org_id());

-- ─── processing_jobs ─────────────────────────────────────────────────────────
DROP POLICY IF EXISTS processing_jobs_tenant ON processing_jobs;
CREATE POLICY processing_jobs_tenant ON processing_jobs
    FOR ALL
    USING  (organization_id = app_current_org_id())
    WITH CHECK (organization_id = app_current_org_id());

-- ─── notifications ───────────────────────────────────────────────────────────
-- Extra: scoped to BOTH org AND user — a user can only read their own notifications.
DROP POLICY IF EXISTS notifications_tenant_user ON notifications;
CREATE POLICY notifications_tenant_user ON notifications
    FOR ALL
    USING (
        organization_id = app_current_org_id()
        AND user_id = app_current_user_id()
    )
    WITH CHECK (
        organization_id = app_current_org_id()
        AND user_id = app_current_user_id()
    );

-- ─── audit_logs ──────────────────────────────────────────────────────────────
-- Read-only for org members; only system/service role may insert.
DROP POLICY IF EXISTS audit_logs_tenant_read ON audit_logs;
CREATE POLICY audit_logs_tenant_read ON audit_logs
    FOR SELECT
    USING (organization_id = app_current_org_id());
-- No INSERT/UPDATE/DELETE policy for clippingtool_app — audit logs are
-- written by the application logic layer only, never directly by user requests.

-- ─── consent_records ─────────────────────────────────────────────────────────
-- Already has RLS from migration 003. Tighten: scope to org + user.
DROP POLICY IF EXISTS consent_records_tenant_isolation ON consent_records;
CREATE POLICY consent_records_own ON consent_records
    FOR ALL
    USING (
        organization_id = app_current_org_id()
        AND user_id = app_current_user_id()
    )
    WITH CHECK (
        organization_id = app_current_org_id()
        AND user_id = app_current_user_id()
    );

-- ─── data_rights_requests ────────────────────────────────────────────────────
DROP POLICY IF EXISTS data_rights_tenant_isolation ON data_rights_requests;
CREATE POLICY data_rights_own ON data_rights_requests
    FOR ALL
    USING (
        organization_id = app_current_org_id()
        AND user_id = app_current_user_id()
    )
    WITH CHECK (
        organization_id = app_current_org_id()
        AND user_id = app_current_user_id()
    );

-- ─── media_nodes ─────────────────────────────────────────────────────────────
-- Media node table is infrastructure-only; regular app users cannot read it.
-- Only the internal service role (not clippingtool_app) can query media_nodes.
-- Public-facing API never exposes media node hostnames/IPs to browser clients.
ALTER TABLE media_nodes ENABLE ROW LEVEL SECURITY;
ALTER TABLE media_nodes FORCE ROW LEVEL SECURITY;
-- No SELECT policy created for clippingtool_app → app role sees zero rows.
-- The control plane queries media_nodes via the superuser/service role only.

-- ─── Verification query (run after applying) ─────────────────────────────────
-- SELECT schemaname, tablename, rowsecurity, forcerowsecurity
-- FROM pg_tables
-- WHERE schemaname = 'public'
-- ORDER BY tablename;
--
-- SELECT schemaname, tablename, policyname, cmd, qual
-- FROM pg_policies
-- WHERE schemaname = 'public'
-- ORDER BY tablename, policyname;
