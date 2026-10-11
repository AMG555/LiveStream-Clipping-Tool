-- Migration 020: provisioning_state and vultr_instance_id on media_nodes
--
-- Tracks the lifecycle of auto-provisioned Vultr VMs so the API can:
--   1. Detect and clean up orphaned VMs if provision_and_wait() times out
--      mid-flight across a restart.
--   2. Correlate a media_nodes row with its Vultr instance ID for
--      audit, cost allocation, and forced teardown.
--   3. Distinguish auto-provisioned nodes from manually registered ones.
--
-- Idempotent: all statements use IF NOT EXISTS guards.

BEGIN;

-- The Vultr instance ID returned by POST /v2/instances.
-- NULL for manually registered nodes.
ALTER TABLE media_nodes
    ADD COLUMN IF NOT EXISTS vultr_instance_id TEXT;

-- Whether this node was created by the auto-provisioner (true)
-- or registered manually by an operator (false / NULL).
ALTER TABLE media_nodes
    ADD COLUMN IF NOT EXISTS auto_provisioned BOOLEAN NOT NULL DEFAULT false;

COMMENT ON COLUMN media_nodes.vultr_instance_id IS
    'Vultr instance ID for auto-provisioned nodes. NULL for manually registered nodes. '
    'Used to destroy orphaned VMs on timeout.';

COMMENT ON COLUMN media_nodes.auto_provisioned IS
    'True when this node was booted by MediaNodeProvisioner. '
    'False / NULL for nodes registered manually via provision-media-node.sh.';

-- Index so the API can quickly find auto-provisioned nodes for cleanup.
CREATE INDEX IF NOT EXISTS idx_media_nodes_auto_provisioned
    ON media_nodes (auto_provisioned)
    WHERE auto_provisioned = true;

COMMIT;
