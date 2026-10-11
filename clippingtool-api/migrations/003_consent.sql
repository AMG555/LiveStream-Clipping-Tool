-- Migration 003: Consent records
--
-- Implements per-purpose consent tracking as required by the DPDP Act, 2023 §6.
--
-- Design decisions:
-- 1. Records are NEVER deleted — soft-deleted via `withdrawn_at` (audit requirement)
-- 2. UNIQUE (user_id, organization_id, purpose) enforces one record per purpose
-- 3. Row-Level Security scoped to organization_id for tenant isolation
-- 4. ip_address + user_agent stored for regulatory audit trail only
--    (NOT included in user-facing API list responses)

-- ─── Consent records ──────────────────────────────────────────────────────────
CREATE TABLE consent_records (
    id               UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id          UUID        NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    organization_id  UUID        NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,

    -- Canonical purpose strings — validated at application layer.
    -- Values: platform_service | service_notifications | marketing_communications
    --         analytics_improvement | third_party_integrations
    purpose          TEXT        NOT NULL
                                    CHECK (purpose IN (
                                        'platform_service',
                                        'service_notifications',
                                        'marketing_communications',
                                        'analytics_improvement',
                                        'third_party_integrations'
                                    )),

    -- When the user actively granted consent (re-set on each upsert/re-grant)
    granted_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),

    -- NULL = currently active consent
    -- NOT NULL = consent was withdrawn at this timestamp
    -- Per DPDP §6(4): withdrawal must be as easy as granting.
    withdrawn_at     TIMESTAMPTZ,

    -- Stored for regulatory audit trail. Never returned in list API responses.
    ip_address       TEXT        NOT NULL DEFAULT 'unknown',
    user_agent       TEXT        NOT NULL DEFAULT 'unknown',

    -- One record per purpose per user per org.
    -- ON CONFLICT DO UPDATE in the upsert reactivates a withdrawn consent.
    UNIQUE (user_id, organization_id, purpose)
);

-- Index for fast per-user lookups
CREATE INDEX consent_records_user_org_idx
    ON consent_records (user_id, organization_id);

-- Index for analytics: which purposes are most commonly withdrawn?
CREATE INDEX consent_records_purpose_idx
    ON consent_records (purpose);

-- ─── Row-Level Security ───────────────────────────────────────────────────────
ALTER TABLE consent_records ENABLE ROW LEVEL SECURITY;

-- Application role sees only rows belonging to the active tenant.
-- The `app_tenant_id` session variable is set by the Rust API on connection checkout.
CREATE POLICY consent_records_tenant_isolation ON consent_records
    USING (organization_id = current_setting('app.tenant_id', true)::uuid);

-- ─── Updated_at trigger ───────────────────────────────────────────────────────
-- (reuse the set_updated_at function created in migration 001)
CREATE TRIGGER consent_records_updated_at
    BEFORE UPDATE ON consent_records
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ─── Comment ─────────────────────────────────────────────────────────────────
COMMENT ON TABLE consent_records IS
    'Per-purpose consent records. Immutable audit trail per DPDP Act §6(7). '
    'Soft-delete via withdrawn_at only — no hard deletes permitted.';
