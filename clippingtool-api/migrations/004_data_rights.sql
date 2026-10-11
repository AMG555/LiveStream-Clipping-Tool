-- Migration 004: Data rights requests
--
-- Implements the data principal rights framework per DPDP Act, 2023 §12–§16.
--
-- Right types and applicable DPDP sections:
--   access       → §12 Right to information
--   correction   → §13 Right to correction
--   erasure      → §13 Right to erasure
--   portability  → §13 (data export)
--   grievance    → §14 Right to grievance redressal (72-hour SLA)
--
-- Status lifecycle:
--   submitted → acknowledged → in_review → completed | rejected
--
-- Design decisions:
-- 1. Requests are immutable once submitted (status updated by ops team via admin UI)
-- 2. RLS scoped to organization_id
-- 3. resolution_note recorded for audit; may include references to Borad notifications

-- ─── Data rights requests ─────────────────────────────────────────────────────
CREATE TABLE data_rights_requests (
    id               UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id          UUID        NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    organization_id  UUID        NOT NULL REFERENCES organizations(id) ON DELETE RESTRICT,

    -- The specific right being exercised
    right_type       TEXT        NOT NULL
                                    CHECK (right_type IN (
                                        'access',
                                        'correction',
                                        'erasure',
                                        'portability',
                                        'grievance'
                                    )),

    -- Request lifecycle status
    status           TEXT        NOT NULL DEFAULT 'submitted'
                                    CHECK (status IN (
                                        'submitted',
                                        'acknowledged',
                                        'in_review',
                                        'completed',
                                        'rejected'
                                    )),

    -- Optional free-text description from the user (max 4000 chars enforced at API layer)
    description      TEXT,

    -- Resolution note filled in by the operations team on completion/rejection
    resolution_note  TEXT,

    -- Timestamps
    submitted_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    resolved_at      TIMESTAMPTZ
);

-- Indexes
CREATE INDEX data_rights_user_org_idx
    ON data_rights_requests (user_id, organization_id);

CREATE INDEX data_rights_status_idx
    ON data_rights_requests (status);

CREATE INDEX data_rights_right_type_idx
    ON data_rights_requests (right_type);

-- For SLA monitoring: find requests still open after their SLA window
CREATE INDEX data_rights_submitted_at_idx
    ON data_rights_requests (submitted_at)
    WHERE status IN ('submitted', 'acknowledged', 'in_review');

-- ─── Row-Level Security ───────────────────────────────────────────────────────
ALTER TABLE data_rights_requests ENABLE ROW LEVEL SECURITY;

CREATE POLICY data_rights_tenant_isolation ON data_rights_requests
    USING (organization_id = current_setting('app.tenant_id', true)::uuid);

-- ─── Updated_at trigger ───────────────────────────────────────────────────────
CREATE TRIGGER data_rights_requests_updated_at
    BEFORE UPDATE ON data_rights_requests
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ─── Comments ─────────────────────────────────────────────────────────────────
COMMENT ON TABLE data_rights_requests IS
    'DPDP Act §12-§16 data principal rights requests. '
    'Immutable after submission; status updated by ops team. '
    'Grievance requests (right_type=grievance) have a 72-hour SLA per §14.';

COMMENT ON COLUMN data_rights_requests.resolution_note IS
    'Internal note written by the ops team. May be shared with the user upon request. '
    'Never include authentication tokens or keys in this field.';
