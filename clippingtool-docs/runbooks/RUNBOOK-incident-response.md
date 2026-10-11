# Runbook: Incident response

---

## Severity levels

| Level | Definition | Response time |
|---|---|---|
| **P0 — Critical** | All live streams down, database unreachable, complete service outage | Immediate |
| **P1 — High** | Significant customer impact: clipping broken, >10% streams affected | < 15 minutes |
| **P2 — Medium** | Partial degradation: some features unavailable, single node down | < 1 hour |
| **P3 — Low** | Minor issue: single customer affected, non-critical feature broken | < 4 hours |

---

## P0 / P1 Response procedure

### Step 1 — Acknowledge and declare incident

1. Join the incident channel (Slack: `#incidents` or your equivalent)
2. Post: `Incident declared: [brief description]. IC: @yourname. Started: [time]`
3. Designate an Incident Commander (IC) — the person coordinating, NOT necessarily fixing

### Step 2 — Assess impact

```bash
# Check API health
curl https://api.clippingtool.com/health

# Check all media node states
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/internal/media-nodes | jq '[.[] | {id, state, active_streams}]'

# Check all worker states
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/internal/workers | jq '[.[] | {id, state, active_jobs}]'

# Check Redis queue depths
redis-cli -u $REDIS_URL LLEN clip-copy
redis-cli -u $REDIS_URL LLEN clip-transcode

# Check database connectivity
psql $DATABASE_URL -c "SELECT 1"

# Check recent error rate in logs
# (command depends on your log aggregation tool)
```

### Step 3 — Identify the blast radius

Ask:
- Which organizations are affected?
- Which streams are affected?
- Is this a media plane issue, processing plane issue, or control plane issue?
- Is data loss involved?

### Step 4 — Mitigate first, investigate second

For **media plane outage** (streams down):

```bash
# Check MediaMTX status on affected node
ssh admin@<node-ip>
sudo systemctl status mediamtx.service
sudo journalctl -u mediamtx.service --since "10 minutes ago"

# Restart if crashed
sudo systemctl restart mediamtx.service
```

For **processing plane backlog** (jobs not processing):

```bash
# Check worker status
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/internal/workers

# Restart a stuck worker
ssh admin@<worker-ip>
sudo systemctl restart clippingtool-worker.service
```

For **API unavailable**:

```bash
# Check API process on each instance
ssh admin@<api-ip>
sudo systemctl status clippingtool-api.service
sudo journalctl -u clippingtool-api.service --since "10 minutes ago"

# Restart if needed
sudo systemctl restart clippingtool-api.service
```

For **database issues** — see [RUNBOOK-database-backup-restore.md](RUNBOOK-database-backup-restore.md)

### Step 5 — Communicate to affected customers

If P0 or P1, post a status update within 15 minutes of incident declaration.
Use your status page (StatusPage.io or equivalent).

Template:
```
We are currently investigating an issue affecting [feature].
We will provide an update within [30] minutes.
```

### Step 6 — Resolve and verify

After mitigation:
1. Verify the affected systems are healthy
2. Verify affected customers have their service restored
3. Post resolution notice to status page and incident channel

### Step 7 — Write post-mortem (P0 / P1)

Within 48 hours of resolution, write a post-mortem covering:
- Timeline of events
- Root cause
- What worked, what didn't
- Action items to prevent recurrence

Store post-mortems in `clippingtool-docs/post-mortems/` (create folder if needed).

---

## Useful diagnostic commands

```bash
# Recent API errors
curl -H "Authorization: Bearer <admin-token>" \
  "https://api.clippingtool.com/v1/internal/audit?action=error&limit=50"

# Failed jobs in last hour
psql $DATABASE_URL -c "
  SELECT type, count(*), max(error_message)
  FROM processing_jobs
  WHERE status = 'failed'
    AND created_at > now() - interval '1 hour'
  GROUP BY type;
"

# Dead-letter queue contents
redis-cli -u $REDIS_URL LRANGE clip-copy:dead 0 -1
redis-cli -u $REDIS_URL LRANGE clip-transcode:dead 0 -1

# NVMe disk usage on media nodes
df -h /data  # Run on each media node via SSH

# Active stream count per node
psql $DATABASE_URL -c "
  SELECT mn.hostname, mn.region, mn.state, mn.active_streams, mn.last_heartbeat_at
  FROM media_nodes mn
  ORDER BY mn.active_streams DESC;
"
```

---

## See also

- [Database backup/restore](RUNBOOK-database-backup-restore.md)
- [Drain media node](RUNBOOK-drain-media-node.md)
- [Drain FFmpeg worker](RUNBOOK-drain-ffmpeg-worker.md)
