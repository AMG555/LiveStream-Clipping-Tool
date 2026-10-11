-- Migration 011: Replace Clerk auth with Supabase Auth
--
-- This migration transitions the authentication layer from Clerk (external SaaS)
-- to Supabase Auth (built into the Supabase Pro PostgreSQL instance we're using).
--
-- Key changes:
--   1. Add `auth_user_id TEXT UNIQUE` — the `sub` claim from Supabase Auth JWTs.
--      (Supabase Auth sub = UUID, whereas Clerk sub = "user_2abc..." string)
--   2. Copy `clerk_user_id` → `auth_user_id` for any existing rows (zero-downtime).
--   3. Keep `clerk_user_id` for the transition period (drop in migration 012 after
--      all clients are migrated).
--   4. Remove the Clerk-specific webhook route from application config.
--
-- SUPABASE AUTH MODEL:
--   - Supabase Auth stores users in the `auth.users` table (managed by Supabase).
--   - We maintain our own `public.users` table linked by `auth_user_id` = `auth.users.id`.
--   - A Postgres function + trigger in `auth` schema syncs new signups automatically.
--   - On first login, the Rust middleware does a JIT upsert (same as Clerk path).
--
-- SUPABASE POSTGRES RLS NOTE (CRITICAL):
--   Supabase managed Postgres uses Supavisor as its connection pooler.
--   The Supavisor has two modes:
--     - Transaction mode (port 6543): each statement may use a different connection.
--       SET LOCAL is TRANSACTION-scoped and is LOST between statements. RLS BREAKS.
--     - Session mode (port 5432): connections are sticky. SET LOCAL works correctly.
--   ALWAYS use port 5432 (session mode) for DATABASE_URL and SUPERUSER_DATABASE_URL.
--   Never use port 6543 for application connections that rely on SET LOCAL.

-- ─── 1. Add auth_user_id column ────────────────────────────────────────────────

ALTER TABLE users
    ADD COLUMN IF NOT EXISTS auth_user_id TEXT;

-- Index for O(1) lookup in JWT middleware and ON CONFLICT target
ALTER TABLE users
    DROP CONSTRAINT IF EXISTS users_auth_user_id_key;
ALTER TABLE users
    ADD CONSTRAINT users_auth_user_id_key UNIQUE (auth_user_id);

-- ─── 2. Backfill auth_user_id from clerk_user_id for existing rows ─────────────
-- For a fresh Supabase deployment, this is a no-op (no existing users).
-- For a migration from Clerk: you must import Clerk users into Supabase Auth first,
-- then run a backfill script that maps clerk_user_id → supabase_auth_uuid.
-- The backfill script should be run BEFORE this migration is applied in production.
-- Example backfill (run separately after user import):
--   UPDATE users u
--   SET auth_user_id = import_map.supabase_auth_id
--   FROM clerk_to_supabase_import_map import_map
--   WHERE u.clerk_user_id = import_map.clerk_user_id;

-- For new installs: the column starts NULL and is populated on first login via JIT upsert.

-- ─── 3. Supabase Auth → public.users sync function ────────────────────────────
-- This Postgres function is called by a Supabase Auth trigger when a new user
-- signs up via Supabase Auth. It creates a matching row in public.users.
-- This replaces the Clerk `user.created` webhook.
--
-- The function lives in the `public` schema (not `auth`) because the Supabase
-- anon/authenticated roles only have access to `public`.

CREATE OR REPLACE FUNCTION public.handle_supabase_auth_user_created()
    RETURNS TRIGGER
    LANGUAGE plpgsql
    SECURITY DEFINER   -- runs as the function owner (superuser), not the caller
    SET search_path = public
AS $$
BEGIN
    INSERT INTO public.users (
        auth_user_id,
        email,
        display_name,
        status
    )
    VALUES (
        NEW.id::TEXT,
        NEW.email,
        -- Use raw_user_meta_data for display_name if set during signup
        COALESCE(
            NEW.raw_user_meta_data->>'full_name',
            NEW.raw_user_meta_data->>'name',
            NEW.raw_user_meta_data->>'display_name'
        ),
        'active'
    )
    ON CONFLICT (auth_user_id) DO UPDATE
        SET email      = EXCLUDED.email,
            updated_at = NOW();
    RETURN NEW;
END;
$$;

-- ─── 4. Trigger on auth.users ─────────────────────────────────────────────────
-- Note: Supabase exposes the auth schema and allows triggers on auth.users.
-- This trigger fires AFTER INSERT (new signup) and AFTER UPDATE (profile update).
-- In Supabase dashboard: Database → Triggers, or via SQL below.

-- Ensure auth schema and auth.users stub exist (for standalone Postgres / local dev)
CREATE SCHEMA IF NOT EXISTS auth;
CREATE TABLE IF NOT EXISTS auth.users (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    email TEXT,
    raw_user_meta_data JSONB DEFAULT '{}'::jsonb
);

-- Drop if already exists (idempotent)
DROP TRIGGER IF EXISTS on_auth_user_created
    ON auth.users;

-- Create trigger for new signups
CREATE TRIGGER on_auth_user_created
    AFTER INSERT ON auth.users
    FOR EACH ROW
    EXECUTE FUNCTION public.handle_supabase_auth_user_created();

-- Separate trigger for email updates on existing users
CREATE OR REPLACE FUNCTION public.handle_supabase_auth_user_updated()
    RETURNS TRIGGER
    LANGUAGE plpgsql
    SECURITY DEFINER
    SET search_path = public
AS $$
BEGIN
    UPDATE public.users
    SET    email      = NEW.email,
           updated_at = NOW()
    WHERE  auth_user_id = NEW.id::TEXT;
    RETURN NEW;
END;
$$;

DROP TRIGGER IF EXISTS on_auth_user_updated
    ON auth.users;

CREATE TRIGGER on_auth_user_updated
    AFTER UPDATE OF email ON auth.users
    FOR EACH ROW
    EXECUTE FUNCTION public.handle_supabase_auth_user_updated();

-- ─── 5. Update the `set_updated_at` trigger if not already present ─────────────
-- (should exist from migration 001, but guard here)

CREATE OR REPLACE FUNCTION set_updated_at()
    RETURNS TRIGGER
    LANGUAGE plpgsql
AS $$
BEGIN
    NEW.updated_at = NOW();
    RETURN NEW;
END;
$$;

-- ─── 6. RLS: The existing policies use app_current_user_id() which reads the
-- session variable app.current_user_id. The Rust middleware now sets this from
-- the Supabase Auth JWT sub claim (after looking up the internal UUID).
-- No policy changes needed — the RLS model is auth-provider-agnostic.

-- ─── 7. Verify: once migration is applied, check both columns exist ────────────
-- SELECT column_name, data_type, is_nullable
-- FROM information_schema.columns
-- WHERE table_name = 'users'
--   AND column_name IN ('clerk_user_id', 'auth_user_id');
--
-- Both should appear. clerk_user_id can be dropped in migration 012 after
-- full validation that all users have auth_user_id populated.
