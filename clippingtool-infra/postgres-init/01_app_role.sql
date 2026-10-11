-- ─────────────────────────────────────────────────────────────────────────────
-- postgres-init/01_app_role.sql
--
-- Creates the `clippingtool_app` role used by the Rust API at runtime.
--
-- IMPORTANT SEPARATION:
--   superuser (clippingtool)  → runs migrations, can bypass RLS
--   app role  (clippingtool_app) → used by the running API; CANNOT bypass RLS
--
-- This ensures that all API queries are subject to PostgreSQL Row-Level Security
-- policies. A bug in the app code cannot accidentally read another tenant's data.
-- ─────────────────────────────────────────────────────────────────────────────

-- Create the app role if it doesn't exist
DO $$
BEGIN
    IF NOT EXISTS (SELECT FROM pg_catalog.pg_roles WHERE rolname = 'clippingtool_app') THEN
        CREATE ROLE clippingtool_app
            LOGIN
            PASSWORD 'localdev_app'     -- overridden by POSTGRES_APP_PASSWORD in production
            NOSUPERUSER
            NOCREATEDB
            NOCREATEROLE
            NOREPLICATION;
    END IF;
END
$$;

-- Grant connection to the database
GRANT CONNECT ON DATABASE clippingtool TO clippingtool_app;

-- Grant usage on the public schema
GRANT USAGE ON SCHEMA public TO clippingtool_app;

-- Grant DML on all existing tables
GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO clippingtool_app;

-- Grant usage on all existing sequences (for SERIAL / BIGSERIAL primary keys)
GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO clippingtool_app;

-- Ensure future tables/sequences created by migrations are also accessible
ALTER DEFAULT PRIVILEGES IN SCHEMA public
    GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO clippingtool_app;

ALTER DEFAULT PRIVILEGES IN SCHEMA public
    GRANT USAGE, SELECT ON SEQUENCES TO clippingtool_app;

-- NOTE: The app role is NOT a superuser and does NOT have BYPASSRLS.
-- PostgreSQL RLS policies will be evaluated for every query this role executes.
-- The `set_rls_context()` function (called by the API on every connection)
-- sets `app.current_user_id` which RLS policies read via current_setting().
