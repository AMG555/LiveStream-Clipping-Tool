-- Migration 018: Credential encryption key rotation support
--
-- PROBLEM
-- -------
-- The CREDENTIAL_ENCRYPTION_KEY is a single static AES-256-GCM key stored in
-- the environment. When this key must be rotated (periodic rotation policy,
-- suspected compromise), there is no mechanism to re-encrypt existing
-- destination credentials without downtime.
--
-- SOLUTION
-- --------
-- Add a `key_version` column to `destination_credentials`. This allows the
-- application to:
--   1. Introduce a new key version (new env var CREDENTIAL_ENCRYPTION_KEY_V2)
--   2. Re-encrypt all credentials in a background job (reading with old key,
--      writing with new key + bumping key_version)
--   3. Remove the old key from the environment once all rows are migrated
--
-- The re-encryption job is implemented as a Rust binary in
-- `clippingtool-api/src/bin/rotate_credentials.rs`.
--
-- KEY VERSIONING SCHEME
-- ---------------------
-- key_version = 1: original CREDENTIAL_ENCRYPTION_KEY (current)
-- key_version = 2: CREDENTIAL_ENCRYPTION_KEY_V2 (next rotation)
-- key_version = N: CREDENTIAL_ENCRYPTION_KEY_VN
--
-- The API reads the current key version from the row and selects the
-- corresponding env var. This allows zero-downtime rotation.

-- ── 1. Add key_version column ────────────────────────────────────────────────

ALTER TABLE destination_credentials
    ADD COLUMN IF NOT EXISTS key_version INTEGER NOT NULL DEFAULT 1;

COMMENT ON COLUMN destination_credentials.key_version IS
    'Identifies which CREDENTIAL_ENCRYPTION_KEY_VN was used to encrypt this row. '
    'Version 1 = original CREDENTIAL_ENCRYPTION_KEY. '
    'Increment this and update the ciphertext columns when rotating the key. '
    'See: docs/runbooks/CREDENTIAL_ROTATION.md';

-- ── 2. Add index for rotation job (scan for rows on old key version) ─────────
-- Note: subquery predicates are not valid in partial indexes; a plain index
-- on key_version is sufficient — the rotation job scans rarely.

CREATE INDEX IF NOT EXISTS
    idx_destination_credentials_key_version
    ON destination_credentials (key_version);
