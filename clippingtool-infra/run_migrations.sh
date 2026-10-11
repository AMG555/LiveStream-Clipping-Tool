#!/bin/bash
set -e
for f in /migrations/016_soft_delete_vacuum.sql \
          /migrations/017_stream_state_enums.sql \
          /migrations/018_credential_key_rotation.sql \
          /migrations/019_reconcile_failure_count.sql \
          /migrations/020_media_node_provisioner.sql \
          /migrations/021_pagination_indexes.sql \
          /migrations/022_stream_destinations.sql; do
  echo "=== $f ==="
  psql -U clippingtool -d clippingtool -f "$f"
done
echo "ALL DONE"
