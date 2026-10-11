-- Migration 002: Add auth_user_id column (originally clerk_user_id; superseded by migration 011)
--
-- HISTORICAL NOTE: This migration originally set up Clerk authentication.
-- Migration 011 (011_supabase_auth.sql) migrated from Clerk to Supabase Auth.
-- The `clerk_user_id` column added here is preserved for transition compatibility;
-- it is superseded by the `auth_user_id` column added in migration 011.
--
-- DO NOT rename or remove this file — SQLx tracks applied migrations by filename hash.
-- The column names in the SQL below must not change; they are part of the applied schema.
--
-- This migration:
--   1. Adds clerk_user_id column (nullable — used as auth_user_id alias post-011)
--   2. Adds unique index on clerk_user_id
--   3. Removes password_hash column (auth provider owns passwords)
--   4. Makes clerk_user_id NOT NULL after backfill (see note below)
--
-- For new installs (post-migration-011): clerk_user_id is populated but auth_user_id
-- is the live column. Both can coexist until clerk_user_id is dropped in a future migration.

-- Step 1: Add clerk_user_id (nullable for migration safety)
ALTER TABLE users
    ADD COLUMN IF NOT EXISTS clerk_user_id TEXT;

-- Step 2: Unique index for O(1) lookup in JWT middleware
CREATE UNIQUE INDEX IF NOT EXISTS users_clerk_user_id_idx
    ON users (clerk_user_id)
    WHERE clerk_user_id IS NOT NULL;

-- Step 3: Remove password_hash (Clerk owns passwords; we never store them)
ALTER TABLE users
    DROP COLUMN IF EXISTS password_hash;

-- Step 4: Make clerk_user_id NOT NULL
-- Run this only after all existing users have been assigned a clerk_user_id.
-- On a fresh database with no users, run immediately.
-- On an existing database: run after Clerk user import is complete.
--
-- ALTER TABLE users ALTER COLUMN clerk_user_id SET NOT NULL;

-- Step 5: Add status column if not already present
ALTER TABLE users
    ADD COLUMN IF NOT EXISTS status TEXT NOT NULL DEFAULT 'active'
        CHECK (status IN ('active', 'deactivated'));
