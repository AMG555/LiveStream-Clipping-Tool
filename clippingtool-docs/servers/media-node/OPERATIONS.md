# Media Node — Operations

---

## Node lifecycle operations

### Set a node to DRAINING (maintenance prep)

When you need to maintain, upgrade, or decommission a node:

```bash
# Via the API — sets state to DRAINING
# New streams stop being assigned; existing streams continue
curl -X PATCH https://api.clippingtool.com/v1/admin/media-nodes/<node-id> \
  -H "Authorization: Bearer <admin-token>" \
  -H "Content-Type: application/json" \
  -d '{"state": "draining"}'
```

After setting DRAINING:
- The scheduler **stops assigning new channels** to this node
- Existing live channels **continue uninterrupted**
- Monitor `active_streams` until it reaches 0 (all streams ended)
- Then proceed with maintenance

```bash
# Poll until active_streams = 0
watch -n 30 'curl -s https://api.clippingtool.com/v1/admin/media-nodes/<node-id> \
  -H "Authorization: Bearer <admin-token>" | jq .data.active_streams'
```

### Set a node to MAINTENANCE

After `active_streams` reaches 0:

```bash
curl -X PATCH https://api.clippingtool.com/v1/admin/media-nodes/<node-id> \
  -H "Authorization: Bearer <admin-token>" \
  -H "Content-Type: application/json" \
  -d '{"state": "maintenance"}'
```

Now you can safely stop MediaMTX and the agent.

### Return a node to ACTIVE

After maintenance is complete:

```bash
# Restart services
sudo systemctl start mediamtx
sudo systemctl start clippingtool-agent

# The agent will re-register and report health
# Set state back to ACTIVE
curl -X PATCH https://api.clippingtool.com/v1/admin/media-nodes/<node-id> \
  -H "Authorization: Bearer <admin-token>" \
  -H "Content-Type: application/json" \
  -d '{"state": "active"}'
```

The node immediately becomes eligible for new stream assignments.

---

## Adding a new media node

See [DEPLOYMENT.md](DEPLOYMENT.md) for full setup instructions.

**Summary of what happens:**
1. New node starts MediaMTX + agent
2. Agent POSTs to `/v1/media-nodes/register` with name, region, capacity
3. Rust API creates `media_nodes` row with state = `provisioning`
4. Agent completes startup health checks
5. API transitions node to `active`
6. Scheduler begins assigning new channels to this node

**What is NOT affected:**
- Existing live channels on other nodes
- Active FFmpeg jobs
- The control plane

---

## MediaMTX upgrade

```bash
# 1. Set node to DRAINING
# 2. Wait for active_streams = 0
# 3. Stop services
sudo systemctl stop clippingtool-agent
sudo systemctl stop mediamtx

# 4. Download and install new MediaMTX binary
wget https://github.com/bluenviron/mediamtx/releases/download/v<NEW_VERSION>/...
sudo mv mediamtx /usr/local/bin/mediamtx

# 5. Test configuration (dry-run)
mediamtx /etc/mediamtx/mediamtx.yml --check

# 6. Restart
sudo systemctl start mediamtx
sudo systemctl start clippingtool-agent

# 7. Verify
journalctl -u mediamtx -f
curl http://127.0.0.1:9997/v3/config/global/get

# 8. Set back to ACTIVE
```

---

## Monitoring

### Key metrics to watch

| Metric | Warning threshold | Critical threshold |
|---|---|---|
| `active_streams / capacity_streams` | 70% | 90% |
| NVMe write throughput | 70% of rated | 90% |
| NVMe disk usage | 70% | 85% |
| CPU usage | 70% | 85% |
| Memory usage | 75% | 90% |
| Heartbeat age (last seen) | > 30s | > 60s |

### Check node health

```bash
# On the node itself
systemctl status mediamtx
systemctl status clippingtool-agent

# MediaMTX API
curl -s http://127.0.0.1:9997/v3/paths/list | jq '.items | length'   # active streams
curl -s http://127.0.0.1:9997/v3/config/global/get | jq .

# Disk
df -h /mnt/nvme
iostat -x 1 5    # I/O stats

# Network
nload             # Real-time bandwidth
```

### Agent heartbeat verification

```bash
# Check the agent is sending heartbeats (control plane view)
curl -s https://api.clippingtool.com/v1/admin/media-nodes/<node-id> \
  -H "Authorization: Bearer <admin-token>" | jq '.data | {name, state, active_streams, last_heartbeat_at}'
```

If `last_heartbeat_at` is > 60 seconds old, the agent may be down or the
network connection to the control plane is broken.

---

## NVMe management

### Disk usage monitoring

```bash
# Current usage
df -h /mnt/nvme

# Segments by stream
du -sh /mnt/nvme/recordings/stream-*/

# Oldest segment (should be within DVR window)
ls -lt /mnt/nvme/recordings/**/*.ts | tail -5
```

### Manual cleanup (emergency)

If disk usage reaches critical levels before the archiver job runs:

```bash
# Find and archive segments older than 72 hours to R2, then delete locally
# (use the archiver script from clippingtool-infra/scripts/archive-segments.sh)
# Never delete segments that are not yet in the recording_segments table — the
# API will lose track of them and clips spanning those times will fail.
```

---

## Troubleshooting

### Broadcaster can't connect on port 1935

```bash
# Check MediaMTX is listening
ss -tlnp | grep 1935

# Check firewall
ufw status | grep 1935

# Check MediaMTX logs
journalctl -u mediamtx -f
```

### Stream not recording to NVMe

```bash
# Check recording path exists and is writable
ls -la /mnt/nvme/recordings/

# Check MediaMTX config
cat /etc/mediamtx/mediamtx.yml | grep -A3 record

# Check NVMe disk space
df -h /mnt/nvme
```

### Agent not registering with control plane

```bash
journalctl -u clippingtool-agent -f

# Common causes:
# - CONTROL_PLANE_URL is wrong
# - NODE_API_TOKEN doesn't match what the API expects
# - Network / firewall blocking outbound HTTPS from node to control plane
```

### Node stuck in PROVISIONING state

The agent transitions the node from PROVISIONING to ACTIVE after startup
health checks pass. If it stays in PROVISIONING:

```bash
journalctl -u clippingtool-agent -f
# Look for "health check failed" or "registration failed"
```
