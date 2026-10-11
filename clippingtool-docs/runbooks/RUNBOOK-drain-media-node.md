# Runbook: Drain a MediaMTX node

Use this runbook before performing maintenance, upgrades, or decommissioning a MediaMTX node.
This procedure ensures **zero disruption to existing live streams**.

---

## When to use

- Before upgrading MediaMTX binary version
- Before upgrading the OS or applying kernel updates requiring a reboot
- Before replacing the NVMe drive
- Before decommissioning the node permanently

---

## What draining does

Setting a node to `DRAINING` state:

1. The Rust scheduler **stops assigning new streams** to this node.
2. For standard streams: existing streams continue running until manually disconnected.
3. For 24/7 live news channels with dual playout (see [ADR-022](../adr/ADR-022-zero-downtime-maintenance-and-rolling-upgrades.md)):
   - The stream's `active_media_node_id` is migrated to its standby `backup_media_node_id`.
   - Outbound restream forwards (YouTube, Facebook, X) are immediately re-pointed from the backup node via `trigger_restream`.
   - Broadcast viewers switch seamlessly to the standby node.
4. Once `active_streams = 0`, the host is safe for kernel upgrades, OS patching, or reboots.

---

## Step 1 — Identify the node

```bash
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/internal/media-nodes
```

Note the `id` and `active_streams` count for the node you want to drain.

---

## Step 2 — Set node state to DRAINING

```bash
curl -X PATCH \
  -H "Authorization: Bearer <admin-token>" \
  -H "Content-Type: application/json" \
  -d '{"state": "DRAINING"}' \
  https://api.clippingtool.com/v1/internal/media-nodes/<node-id>
```

Verify the state changed:
```bash
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/internal/media-nodes/<node-id>
# Expect: "state": "DRAINING"
```

---

## Step 3 — Monitor active stream count

Poll the node until `active_streams = 0`. This can take from minutes (if channels are
manually switched by operators) to hours (for long 24/7 channels whose owners have not
yet migrated).

```bash
watch -n 30 "curl -s -H 'Authorization: Bearer <admin-token>' \
  https://api.clippingtool.com/v1/internal/media-nodes/<node-id> \
  | jq '.active_streams'"
```

**Do not force-kill MediaMTX while streams are active.** Operators of 24/7 channels must
be notified and should reconnect their encoders to a different stream key (assigned to a
different node) before the count reaches zero.

---

## Step 4 — Notify affected stream operators

For streams that remain on the draining node:

```bash
# List streams on this node
curl -H "Authorization: Bearer <admin-token>" \
  "https://api.clippingtool.com/v1/internal/media-nodes/<node-id>/streams"
```

Contact the organization owners of those streams and ask them to restart their encoders
using the updated RTMP URL (which the scheduler will assign to a healthy node).

---

## Step 5 — Confirm zero active streams

```bash
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/internal/media-nodes/<node-id> | jq '.active_streams'
# Must be: 0
```

---

## Step 6 — Set node to MAINTENANCE

```bash
curl -X PATCH \
  -H "Authorization: Bearer <admin-token>" \
  -H "Content-Type: application/json" \
  -d '{"state": "MAINTENANCE"}' \
  https://api.clippingtool.com/v1/internal/media-nodes/<node-id>
```

---

## Step 7 — Perform maintenance

The node is now safe to maintain:

```bash
ssh admin@<node-ip>
sudo systemctl stop mediamtx.service
sudo systemctl stop clippingtool-agent.service

# Perform maintenance (upgrade, reboot, NVMe replacement, etc.)
```

---

## Step 8 — Return node to ACTIVE (if not decommissioning)

After maintenance is complete:

```bash
ssh admin@<node-ip>
sudo systemctl start mediamtx.service
sudo systemctl start clippingtool-agent.service
```

Verify the agent reconnects and heartbeat resumes, then:

```bash
curl -X PATCH \
  -H "Authorization: Bearer <admin-token>" \
  -H "Content-Type: application/json" \
  -d '{"state": "ACTIVE"}' \
  https://api.clippingtool.com/v1/internal/media-nodes/<node-id>
```

New stream assignments will resume immediately.

---

## Step 8b — Decommission (if permanently removing)

```bash
curl -X PATCH \
  -H "Authorization: Bearer <admin-token>" \
  -H "Content-Type: application/json" \
  -d '{"state": "OFFLINE"}' \
  https://api.clippingtool.com/v1/internal/media-nodes/<node-id>
```

Ensure all segments have been archived to R2 before shutting down the server:

```bash
ssh admin@<node-ip>
cd /opt/clippingtool/media-node
./scripts/sync-to-r2.sh  # Force sync any remaining local segments
sudo systemctl stop mediamtx.service
```

---

## See also

- [Media node lifecycle](../architecture/ARCHITECTURE.md#25-media-node-lifecycle)
- [Adding a new media node](RUNBOOK-add-media-node.md)
