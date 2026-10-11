# ClippingTool Production Incident Runbook

> **Audience:** On-call engineers and SREs.  
> **Scope:** All incidents involving live ingest, recording, clip processing, or the control plane.  
> **Last updated:** See git blame.

---

## Table of Contents

1. [Contact & Escalation Matrix](#1-contact--escalation-matrix)
2. [System Overview](#2-system-overview)
3. [Media Node Offline](#3-media-node-offline)
4. [All Media Nodes Offline](#4-all-media-nodes-offline)
5. [Degraded Streams](#5-degraded-streams)
6. [Failed Streams](#6-failed-streams)
7. [Recording Gap / DVR Continuity Break](#7-recording-gap--dvr-continuity-break)
8. [Worker Queue Backlog](#8-worker-queue-backlog)
9. [API Errors / High Latency](#9-api-errors--high-latency)
10. [Redis Down](#10-redis-down)
11. [Database Failover](#11-database-failover)
12. [Database Backup & Restore](#12-database-backup--restore)
13. [Deployment Rollback](#13-deployment-rollback)
14. [Post-Incident Procedure](#14-post-incident-procedure)
15. [SRT Ingest Not Working / Port Blocked](#15-srt-ingest-not-working--port-blocked)

---

## 1. Contact & Escalation Matrix

| Severity | Response Time | Escalation Path |
|----------|--------------|-----------------|
| Critical | ≤ 5 min | PagerDuty → On-call engineer → Engineering lead → CTO |
| Warning  | ≤ 1 hr  | Slack #ops-warnings → On-call engineer |
| Info     | Next business day | Slack #ops-info |

---

## 2. System Overview

```
Encoder (OBS/Hardware)
    │ RTMP/SRT
    ▼
MediaMTX media node  ←──────── Node Agent (heartbeat every 15s → API)
    │ HLS .ts segments               │
    │ write to NVMe                  ▼
    │                    Control Plane API (Axum)
    ▼                        │          │
Segment Reporter ────────────┘          │ Job enqueue
    │ report to API                     ▼
    │                              Redis queues
    ▼                                   │
R2 (Cloudflare)                         ▼
    ↑                           FFmpeg Worker(s)
    └─── Archive worker ────────────────┘
```

**Key background tasks in the API process:**
- `reconciler` — every 15s, compares desired vs actual stream state
- `heartbeat_monitor` — every 30s, marks nodes offline after 90s of silence
- `autoscaler` — polls queue depths, launches burst worker VMs
- `event_bus` — in-process Tokio broadcast channel for domain events

---

## 3. Media Node Offline

**Alert:** `MediaNodeHeartbeatStale` (critical)  
**Symptoms:** Streams on the affected node show `actual_state = degraded`. New stream placements may fail.

### Diagnosis

```bash
# Check node state in DB
psql $DATABASE_URL -c "
  SELECT id, name, region, state, last_heartbeat_at,
         NOW() - last_heartbeat_at AS stale_for
  FROM media_nodes
  WHERE state != 'active'
  ORDER BY last_heartbeat_at DESC;
"

# Check if the agent is running on the node
ssh <node-host> "systemctl status clippingtool-agent"

# Tail agent logs
ssh <node-host> "journalctl -u clippingtool-agent -n 100 --no-pager"

# Check if MediaMTX is running
ssh <node-host> "systemctl status mediamtx && curl -s http://localhost:9997/v3/paths/list | jq '.items | length'"
```

### Recovery Steps

1. **If agent is crashed:** `ssh <node-host> "systemctl restart clippingtool-agent"`  
   The agent will POST to `/v1/media-nodes-internal/register` on startup and then begin heartbeating. The reconciler will detect the node is back and mark it `active`.

2. **If node is unreachable (network partition):**
   - Provision a replacement node via Terraform: `cd clippingtool-infra/terraform && terraform apply -target=module.media-node-<region>`
   - After the new node registers, manually re-assign affected streams via the admin API or DB update.

3. **If node disk is full:**
   ```bash
   ssh <node-host> "df -h /mnt/nvme"
   # Delete oldest archived segments (already in R2)
   ssh <node-host> "find /mnt/nvme/recordings -name '*.ts' -mtime +1 | head -100 | xargs rm -f"
   ```

4. **Force mark node offline** (if auto-detection is delayed):
   ```bash
   psql $DATABASE_URL -c "
     UPDATE media_nodes SET state = 'offline', updated_at = NOW()
     WHERE id = '<node-uuid>';
   "
   ```

---

## 4. All Media Nodes Offline

**Alert:** `AllMediaNodesOffline` (critical) — total ingest unavailability.

### Immediate Actions

1. Check all nodes simultaneously:
   ```bash
   psql $DATABASE_URL -c "SELECT name, state, last_heartbeat_at FROM media_nodes ORDER BY last_heartbeat_at DESC;"
   ```

2. Try restarting agents on all nodes in parallel:
   ```bash
   for host in $MEDIA_NODE_HOSTS; do
     ssh $host "systemctl restart clippingtool-agent" &
   done
   wait
   ```

3. If all nodes are truly unreachable: provision emergency burst nodes via Terraform or Vultr/Hetzner console.

4. Communicate outage to affected customers via status page.

---

## 5. Degraded Streams

**Alert:** `StreamsDegradedWarning` / `StreamsDegradedHigh`  
**Cause:** Encoder disconnected or media node went offline.

### Diagnosis

```bash
# Find all degraded streams
psql $DATABASE_URL -c "
  SELECT s.id, s.stream_key, s.last_error, n.name AS node_name, n.state AS node_state
  FROM streams s
  LEFT JOIN media_nodes n ON n.id = s.active_media_node_id
  WHERE s.actual_state = 'degraded'
    AND s.deleted_at IS NULL;
"
```

### Recovery

- **Encoder reconnects:** The stream auto-heals. The reconciler detects the path is back in MediaMTX and transitions `degraded → live`. No manual action needed.
- **Encoder permanently offline:** Instruct user to restart their encoder (OBS, hardware encoder). Provide their stream key via the dashboard.
- **Node gone offline:** Follow [§3 Media Node Offline](#3-media-node-offline). Once the node recovers, the reconciler will attempt to restart the stream.

---

## 6. Failed Streams

**Alert:** `StreamFailedState` (critical)  
**Cause:** 3 consecutive reconciliation failures. The reconciler **will not** auto-recover these.

### Recovery

```bash
# Inspect the last error
psql $DATABASE_URL -c "
  SELECT id, stream_key, last_error, reconcile_failures, updated_at
  FROM streams WHERE actual_state = 'failed' AND deleted_at IS NULL;
"

# Reset to stopped (safe — user must restart their encoder)
psql $DATABASE_URL -c "
  UPDATE streams
  SET actual_state = 'stopped', desired_state = 'stopped',
      reconcile_failures = 0, last_error = NULL, updated_at = NOW()
  WHERE actual_state = 'failed' AND id = '<stream-uuid>';
"
```

Notify the affected user and ask them to restart their stream from the dashboard.

---

## 7. Recording Gap / DVR Continuity Break

**Alert:** `RecordingSegmentGap` (critical)

### Diagnosis

```bash
# Check most recent segments for the stream
psql $DATABASE_URL -c "
  SELECT segment_index, ts_start_time, ts_end_time, duration_secs,
         archive_status, created_at
  FROM recording_segments
  WHERE stream_id = '<stream-uuid>'
  ORDER BY segment_index DESC
  LIMIT 20;
"

# Check segment reporter state file on the node
ssh <node-host> "cat /mnt/nvme/recordings/<stream-id>/.reported_segments | wc -l"

# Check actual .ts files
ssh <node-host> "ls -lth /mnt/nvme/recordings/<stream-id>/ | head -20"

# Check MediaMTX HLS output
ssh <node-host> "tail -f /var/log/mediamtx/mediamtx.log | grep 'stream-key'"
```

### Recovery

- **Segment reporter crashed:** `ssh <node-host> "systemctl restart clippingtool-agent"` — the reporter will restart and continue from its `.reported_segments` state file (atomic writes prevent corruption).
- **NVMe full:** See §3 disk-full recovery steps.
- **Gap already occurred:** The gap is recorded in `recording_segments`. Clips spanning the gap will receive a `422 Unprocessable Entity` (gap detected). Notify affected users.

---

## 8. Worker Queue Backlog

**Alert:** `ClipQueueBacklogHigh` or `TranscodeQueueBacklogHigh`

### Diagnosis

```bash
# Check current queue depths via API
curl -H "Authorization: Bearer $WORKER_API_TOKEN" \
     "$API_URL/v1/metrics/queues" | jq .

# Or directly in Redis
redis-cli -h $REDIS_HOST LLEN ct:queue:clip-copy-high
redis-cli -h $REDIS_HOST LLEN ct:queue:clip-copy-normal
redis-cli -h $REDIS_HOST LLEN ct:queue:clip-transcode
redis-cli -h $REDIS_HOST LLEN ct:queue:clip-transcode-heavy

# Check running workers
psql $DATABASE_URL -c "SELECT pool_type, state, hostname, last_heartbeat_at FROM worker_nodes ORDER BY last_heartbeat_at DESC;"
```

### Recovery

1. **Scale up workers:**
   ```bash
   # Provision additional worker VM (Hetzner/Vultr)
   cd clippingtool-infra/terraform
   terraform apply -target=module.worker-<region> -var="worker_count=5"
   ```

2. **Drain dead workers from DB** (workers whose heartbeat has gone stale):
   ```bash
   psql $DATABASE_URL -c "
     UPDATE worker_nodes
     SET state = 'offline'
     WHERE last_heartbeat_at < NOW() - INTERVAL '5 minutes'
       AND state = 'active';
   "
   ```

3. **Verify autoscaler is running:**
   ```bash
   # Check autoscaler log in API process
   curl -s $API_URL/health  # If API is up, background tasks are running
   ```

---

## 9. API Errors / High Latency

**Alert:** `APIHighErrorRate` / `APIHighLatency`

### Common Causes & Diagnosis

```bash
# Check DB connection pool exhaustion
psql $DATABASE_URL -c "SELECT count(*), state FROM pg_stat_activity GROUP BY state;"

# Check recent API error logs (structured JSON)
# If running in Docker:
docker logs clippingtool-api --since=10m 2>&1 | grep '"level":"ERROR"' | tail -50

# Check Prometheus for per-endpoint latency breakdown
# Open Grafana → Dashboard → API Latency
```

### Recovery

- **DB connection exhaustion:** Increase `DATABASE_MAX_CONNECTIONS` env var and restart API. Check for slow queries via `pg_stat_statements`.
- **Memory leak:** Rolling restart: `docker compose -f servers/control-plane/docker-compose.yml up -d --no-deps --force-recreate api`
- **Deployment caused regression:** Follow [§13 Deployment Rollback](#13-deployment-rollback).

---

## 10. Redis Down

**Alert:** `RedisDown` (critical)

**Impact:** All authenticated API requests fail (JWKS cache), rate limiting disabled, job queues unavailable.

### Diagnosis & Recovery

```bash
# Check Redis status
redis-cli -h $REDIS_HOST ping   # Should return PONG

# If using Docker:
docker logs clippingtool-redis --since=10m

# Restart Redis (will lose in-flight queue items; clips may need to be re-queued)
docker compose -f servers/control-plane/docker-compose.yml restart redis
```

> ⚠️ Redis is currently a single instance. For production, deploy Redis Sentinel or Redis Cluster for HA. See `terraform/modules/redis/` for the managed Redis configuration.

---

## 11. Database Failover

PostgreSQL is deployed via `terraform/providers/aws/database/` (RDS Multi-AZ) or manually on a Hetzner dedicated server.

### RDS Multi-AZ Failover (AWS)

RDS Multi-AZ performs automatic failover in 60–120 seconds. The DNS endpoint remains the same. No manual action is needed for the failover itself.

**Monitor failover:**
```bash
aws rds describe-events --source-type db-instance --source-identifier clippingtool-db --duration 60
```

**Verify API reconnects:**
```bash
# sqlx uses a connection pool with automatic reconnection.
# The API will automatically reconnect once the new primary is available.
curl $API_URL/health
```

### Manual PostgreSQL Failover (Streaming Replication)

If using self-managed Postgres with a hot-standby replica:

```bash
# 1. On the standby server:
touch /tmp/postgresql.trigger.5432   # trigger file path in recovery.conf

# OR using pg_ctl:
pg_ctl promote -D /var/lib/postgresql/data

# 2. Update DATABASE_URL in .env and restart the API:
# Edit servers/control-plane/.env → DATABASE_URL=postgres://...<new-primary-host>...
docker compose -f servers/control-plane/docker-compose.yml up -d --no-deps api

# 3. Verify:
psql $DATABASE_URL -c "SELECT pg_is_in_recovery();"  # Should return 'f' (not a replica)
```

---

## 12. Database Backup & Restore

### Automated Backup Schedule

| Backup Type | Schedule | Retention | Storage |
|-------------|----------|-----------|---------|
| Logical dump (pg_dump) | Daily at 02:00 UTC | 30 days | R2 bucket `ct-db-backups` |
| WAL-G continuous WAL archival | Continuous | 7 days | R2 bucket `ct-db-wal` |
| RDS automated snapshots (if AWS) | Daily | 7 days | AWS managed |

### Running a Manual Backup

```bash
# On the API/control-plane server:
PGPASSWORD=$DB_PASSWORD pg_dump \
  --host=$DB_HOST \
  --username=$DB_USER \
  --dbname=$DB_NAME \
  --format=custom \
  --verbose \
  --file="/tmp/clippingtool-$(date +%Y%m%d-%H%M%S).dump"

# Upload to R2:
aws s3 cp /tmp/clippingtool-*.dump s3://ct-db-backups/ \
  --endpoint-url $R2_ENDPOINT_URL
```

### Restore Procedure

```bash
# 1. Stop the API to prevent writes during restore:
docker compose -f servers/control-plane/docker-compose.yml stop api

# 2. Restore from dump:
PGPASSWORD=$DB_PASSWORD pg_restore \
  --host=$DB_HOST \
  --username=$DB_USER \
  --dbname=$DB_NAME \
  --verbose \
  --clean \         # drops existing objects before restoring
  /path/to/backup.dump

# 3. Run any pending migrations:
cd clippingtool-api
sqlx migrate run --database-url "$DATABASE_URL"

# 4. Restart API:
docker compose -f servers/control-plane/docker-compose.yml start api

# 5. Verify:
curl $API_URL/health
psql $DATABASE_URL -c "SELECT COUNT(*) FROM streams;"
```

### Restore Verification Test (run monthly)

```bash
# Restore to a separate test database and run the integration test suite:
TEST_DB="clippingtool_restore_test_$(date +%Y%m%d)"
createdb -h $DB_HOST -U $DB_USER $TEST_DB
pg_restore --host=$DB_HOST --username=$DB_USER \
           --dbname=$TEST_DB --verbose /path/to/latest.dump

# Run migrations on restored DB:
DATABASE_URL="postgres://$DB_USER:$DB_PASSWORD@$DB_HOST/$TEST_DB" \
  sqlx migrate run --database-url "$DATABASE_URL"

# Drop test DB after verification:
dropdb -h $DB_HOST -U $DB_USER $TEST_DB
```

---

## 13. Deployment Rollback

### Container Rollback (Docker Compose)

```bash
# List available image tags:
docker images clippingtool-api --format "{{.Tag}}" | sort -r | head -10

# Rollback to previous version:
PREVIOUS_TAG="v1.2.3"  # replace with actual previous version tag
docker compose -f servers/control-plane/docker-compose.yml \
  up -d --no-deps --force-recreate \
  --pull never \
  -e API_IMAGE_TAG=$PREVIOUS_TAG \
  api

# Verify:
curl $API_URL/health
```

### Database Migration Rollback

ClippingTool uses forward-only migrations (sqlx). To rollback a schema change:

1. **Write a new migration** that reverts the change (e.g., drop the column, restore the constraint).
2. Apply it: `sqlx migrate run --database-url $DATABASE_URL`
3. Deploy the corresponding code rollback.

> Never manually alter the `_sqlx_migrations` table in production.

### Terraform Infrastructure Rollback

```bash
# Review the planned changes:
cd clippingtool-infra/terraform/environments/production
terraform plan -out=rollback.plan

# If a previous state snapshot is available:
terraform state pull > current-state.json
# Restore previous state from backup, then:
terraform apply rollback.plan
```

---

## 14. Post-Incident Procedure

Within **24 hours** of any critical incident:

1. **Timeline:** Document UTC timestamps of: first symptom, alert fired, diagnosis, mitigation, resolution.
2. **Root cause:** Write a 1-paragraph root cause statement (no blame).
3. **Impact:** How many streams affected? How many users? Duration?
4. **Action items:** At least one preventive engineering action with owner and due date.
5. **Publish to:** `docs/post-mortems/YYYY-MM-DD-<incident-slug>.md`

Template:
```markdown
## Post-Mortem: <Title>
**Date:** YYYY-MM-DD  
**Duration:** X minutes  
**Severity:** Critical | Warning  

### Timeline
- HH:MM UTC — ...

### Root Cause
...

### Impact
...

### What Went Well
...

### Action Items
| Action | Owner | Due |
|--------|-------|-----|
| ...    | ...   | ... |
```

---

## 15. SRT Ingest Not Working / Port Blocked

**Symptoms:** SRT broadcaster connects but stream never appears live. RTMP works fine on the same node. No error in broadcaster logs — packets are silently dropped.

**Root cause:** UFW is blocking UDP port 8890. This affects nodes provisioned before the SRT firewall fix was added to `provision-media-node.sh` and `terraform/providers/vultr/media-node/main.tf`.

### Diagnosis

```bash
# From outside the node — check if port 8890/udp is reachable
# (requires nmap; a timeout means the port is firewalled)
nmap -sU -p 8890 <node-ip>

# From inside the node — check UFW status
ssh root@<node-ip> 'ufw status | grep 8890'
# Expected output:  8890/udp   ALLOW IN    Anywhere
# If missing → firewall is blocking SRT ingest

# Confirm MediaMTX is listening on 8890
ssh root@<node-ip> 'ss -ulnp | grep 8890'
# Expected: UNCONN 0 0 0.0.0.0:8890  ... users:(("mediamtx",...))
```

### Fix — single node (fastest)

```bash
ssh root@<node-ip> 'ufw allow 8890/udp comment "SRT ingest (MediaMTX)" && ufw reload'

# Verify:
ssh root@<node-ip> 'ufw status | grep 8890'
```

### Fix — all nodes at once

```bash
# Get all media node IPs from Terraform state
terraform -chdir=clippingtool-infra/terraform/environments/production output -json media_node_ips \
  | jq -r '.[]' \
  | xargs clippingtool-infra/scripts/fix-srt-firewall.sh
```

Or run the dedicated hotfix script directly:

```bash
./clippingtool-infra/scripts/fix-srt-firewall.sh <ip1> <ip2> <ip3>
```

### Fix — via Terraform (remediates all existing + new nodes)

```bash
cd clippingtool-infra/terraform/providers/vultr/media-node
terraform init   # only needed if null provider not yet downloaded
terraform apply  # null_resource.srt_firewall[*] will run remote-exec on all instances
```

### Verify SRT ingest is working

```bash
# Test with ffmpeg from your workstation (requires ffmpeg with SRT support)
ffmpeg -re -i /path/to/test.mp4 -c copy -f mpegts \
  "srt://<node-ip>:8890?streamid=live/test-key&latency=200"

# On the node, confirm MediaMTX sees the path as ready:
ssh root@<node-ip> 'curl -s http://127.0.0.1:9997/v3/paths/get/live/test-key | jq .ready'
# Expected: true
```

### Prevention

New nodes created by Terraform or `provision-media-node.sh` automatically have the rule.  
The `null_resource.srt_firewall` in `main.tf` re-verifies the rule on every `terraform apply`.

