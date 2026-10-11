# ClippingTool — Local Testing & Pre-Production Checklist

> Run every section below before deploying to production.  
> Estimated total time: **~2–3 hours** (most of it is unattended build/run time).

---

## Prerequisites (one-time)

```bash
# Install required tools
docker --version          # ≥ 24.0
docker compose version    # ≥ 2.20
ffmpeg -version           # ≥ 5.0  (for stream simulation)
ab -V                     # Apache Bench — sudo apt install apache2-utils
jq --version              # ≥ 1.6   — sudo apt install jq

# Copy dev environment file
cd clippingtool-infra
cp .env.example .env
# .env already has AUTH_DEV_BYPASS=true and dummy credentials for local dev
```

---

## PHASE 1 — Stack Startup (5 min)

```bash
cd clippingtool-infra

# Start minimal stack: API + DB + Redis + MediaMTX + media-agent + 1 worker
make dev-minimal

# Wait ~60 seconds for builds, then verify:
make smoke-test
```

Expected output from `smoke-test`:
```
  ✓ API responding
  ✓ MediaMTX responding
  ✓ 1 node(s) registered
  ✓ Redis responding
```

If any service fails: `make logs` to see why.

---

## PHASE 2 — Automated QA Suite (2 min, offline)

```bash
cd clippingtool-infra
bash scripts/qa-suite/run-qa-suite.sh
```

**Expected:** All 80+ tests PASS. No failures.

---

## PHASE 3 — Manual API Tests (10 min)

All commands use `AUTH_DEV_BYPASS=true` which accepts any bearer token in dev.

```bash
API="http://localhost:8080"
TOKEN="dev-bypass-pilot-token"

# ── Health ────────────────────────────────────────────────────────────────────
curl -sf $API/health | jq .
# Expected: {"status":"ok","version":"..."}

# ── Auth boundary ─────────────────────────────────────────────────────────────
# Protected route without auth → 401
curl -s -o /dev/null -w "%{http_code}" $API/v1/streams
# Expected: 401

# ── Node token boundary ───────────────────────────────────────────────────────
# Register with wrong token → 401
curl -s -o /dev/null -w "%{http_code}" \
  -X POST $API/v1/media-nodes-internal/register \
  -H "Authorization: Bearer WRONG" \
  -H "Content-Type: application/json" \
  -d '{"name":"test","region":"local","capacity_streams":10}'
# Expected: 401

# ── Organizations ─────────────────────────────────────────────────────────────
curl -s -X POST $API/v1/organizations \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"name":"Test Org","slug":"test-org"}' | jq .
# Expected: {"id":"...","name":"Test Org","slug":"test-org",...}

ORG_ID=$(curl -s $API/v1/organizations \
  -H "Authorization: Bearer $TOKEN" | jq -r '.data[0].id')
echo "ORG_ID=$ORG_ID"

# ── Streams ───────────────────────────────────────────────────────────────────
curl -s -X POST $API/v1/streams \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d "{\"organization_id\":\"$ORG_ID\",\"name\":\"Test Stream\",\"enable_recording\":true}" | jq .
# Expected: {"id":"...","stream_key":"...","desired_state":"stopped",...}

STREAM_ID=$(curl -s $API/v1/streams \
  -H "Authorization: Bearer $TOKEN" | jq -r '.data[0].id')
STREAM_KEY=$(curl -s $API/v1/streams \
  -H "Authorization: Bearer $TOKEN" | jq -r '.data[0].stream_key')
echo "STREAM_ID=$STREAM_ID  STREAM_KEY=$STREAM_KEY"

# ── Start stream ──────────────────────────────────────────────────────────────
curl -s -X POST $API/v1/streams/$STREAM_ID/start \
  -H "Authorization: Bearer $TOKEN" | jq .
# Expected: {"desired_state":"live",...}

# ── Media nodes ───────────────────────────────────────────────────────────────
curl -s $API/v1/media-nodes \
  -H "Authorization: Bearer $TOKEN" | jq '.data[] | {id, name, state, active_streams}'
# Expected: node "mediamtx-local-01" with state "active"

# ── Metrics ───────────────────────────────────────────────────────────────────
curl -s $API/v1/metrics/queues \
  -H "Authorization: Bearer $TOKEN" | jq .

curl -s $API/v1/metrics/nodes \
  -H "Authorization: Bearer $TOKEN" | jq .
```

---

## PHASE 4 — Live Stream Test (10 min)

This is the most important test. Push a real RTMP stream and verify the full ingest→record→clip loop.

```bash
# Push a test stream using ffmpeg (simulates OBS/encoder)
STREAM_KEY="<from Phase 3 above>"
ffmpeg -re \
  -f lavfi -i "testsrc2=size=1280x720:rate=30" \
  -f lavfi -i "sine=frequency=440:sample_rate=48000" \
  -c:v libx264 -b:v 2M -preset ultrafast -tune zerolatency \
  -c:a aac -b:a 64k \
  -f flv "rtmp://localhost:1935/live/$STREAM_KEY" &
FFMPEG_PID=$!

echo "Stream running (PID $FFMPEG_PID). Waiting 15s for stream to stabilise..."
sleep 15
```

### 4a. Verify stream is live in MediaMTX
```bash
curl -s http://localhost:9997/v3/paths/list | jq '.items[] | {name, ready, bytesReceived}'
# Expected: name="live/<stream_key>", ready=true, bytesReceived>0
```

### 4b. Verify stream state transitions to live in DB
```bash
curl -s http://localhost:8080/v1/streams/$STREAM_ID \
  -H "Authorization: Bearer dev-bypass-pilot-token" | jq '.actual_state'
# Expected: "live"  (reconciler runs every 15s — wait up to 20s)
```

### 4c. Verify HLS playback
```bash
curl -sf "http://localhost:8888/live/$STREAM_KEY/index.m3u8" | head -5
# Expected: #EXTM3U header — HLS playlist is live
```

### 4d. Verify recording segments are being written
```bash
# Check segments in docker volume
docker exec ct-min-mediamtx ls /recordings/live/ 2>/dev/null || \
  docker exec ct-mediamtx ls /recordings/live/ 2>/dev/null || \
  echo "Check mediamtx container name with: docker ps"
# Expected: directory with .ts files named by timestamp

# Check segments reported to API
curl -s "http://localhost:8080/v1/recordings/segments?stream_id=$STREAM_ID" \
  -H "Authorization: Bearer dev-bypass-pilot-token" | jq '.data | length'
# Expected: >0 (segments reported by media-agent)
```

### 4e. Create a clip (the core product feature)
```bash
# Wait 30 seconds for segments to accumulate
sleep 30

NOW=$(date -u +"%Y-%m-%dT%H:%M:%SZ")
THIRTY_AGO=$(date -u -d "30 seconds ago" +"%Y-%m-%dT%H:%M:%SZ" 2>/dev/null || \
             date -u -v-30S +"%Y-%m-%dT%H:%M:%SZ")  # macOS fallback

curl -s -X POST http://localhost:8080/v1/clips \
  -H "Authorization: Bearer dev-bypass-pilot-token" \
  -H "Content-Type: application/json" \
  -d "{
    \"organization_id\": \"$ORG_ID\",
    \"stream_id\": \"$STREAM_ID\",
    \"title\": \"Test Clip\",
    \"start_time\": \"$THIRTY_AGO\",
    \"end_time\": \"$NOW\"
  }" | jq .
# Expected: {"id":"...","status":"pending",...} — clip job enqueued

CLIP_ID=$(curl -s -X POST http://localhost:8080/v1/clips \
  -H "Authorization: Bearer dev-bypass-pilot-token" \
  -H "Content-Type: application/json" \
  -d "{\"organization_id\":\"$ORG_ID\",\"stream_id\":\"$STREAM_ID\",\"title\":\"Test2\",\"start_time\":\"$THIRTY_AGO\",\"end_time\":\"$NOW\"}" | jq -r '.id')
```

### 4f. Verify clip job was processed by worker
```bash
# Check queue depths (should drop to 0 after worker processes)
docker exec ct-min-redis redis-cli --no-auth-warning -a devpassword \
  LLEN ct:queue:clip-copy-high \
  LLEN ct:queue:clip-copy-normal 2>/dev/null || \
docker exec ct-redis redis-cli --no-auth-warning -a devpassword \
  LLEN ct:queue:clip-copy-high \
  LLEN ct:queue:clip-copy-normal
# Expected: 0 0  (worker processed the job)

# Check clip status
sleep 10
curl -s "http://localhost:8080/v1/clips/$CLIP_ID" \
  -H "Authorization: Bearer dev-bypass-pilot-token" | jq '{id, status, error}'
# Expected: status="completed" (or "processing")
```

### 4g. Stop stream and verify degraded→stopped transition
```bash
# Kill the ffmpeg encoder
kill $FFMPEG_PID 2>/dev/null || true

echo "Encoder stopped. Waiting 20s for reconciler to detect disconnect..."
sleep 20

curl -s "http://localhost:8080/v1/streams/$STREAM_ID" \
  -H "Authorization: Bearer dev-bypass-pilot-token" | jq '.actual_state'
# Expected: "degraded" (encoder disconnected, reconciler detected it)

# Stop the stream properly
curl -s -X POST "http://localhost:8080/v1/streams/$STREAM_ID/stop" \
  -H "Authorization: Bearer dev-bypass-pilot-token" | jq .

sleep 15
curl -s "http://localhost:8080/v1/streams/$STREAM_ID" \
  -H "Authorization: Bearer dev-bypass-pilot-token" | jq '.actual_state'
# Expected: "stopped"
```

---

## PHASE 5 — Heartbeat Monitor Test (5 min)

Tests the `NodeWentUnhealthy` detection added in this hardening sprint.

```bash
# Freeze a node heartbeat by updating last_heartbeat_at to > 90s ago
docker exec ct-min-postgres psql -U clippingtool -d clippingtool -c "
  UPDATE media_nodes
  SET last_heartbeat_at = NOW() - INTERVAL '120 seconds'
  WHERE name = 'mediamtx-local-01';
"

echo "Waiting 35s for heartbeat_monitor to fire..."
sleep 35

# Verify node was marked offline
docker exec ct-min-postgres psql -U clippingtool -d clippingtool -c "
  SELECT name, state, last_heartbeat_at
  FROM media_nodes
  WHERE name = 'mediamtx-local-01';
"
# Expected: state = 'offline'

# The media-agent will send a new heartbeat within 15s, which will reset it
sleep 20
docker exec ct-min-postgres psql -U clippingtool -d clippingtool -c "
  SELECT name, state, last_heartbeat_at
  FROM media_nodes
  WHERE name = 'mediamtx-local-01';
"
# Expected: state = 'active' again (agent recovered)
```

---

## PHASE 6 — Disconnect & Recovery Test (5 min)

Tests DVR continuity through a temporary network interruption.

```bash
# Start a fresh stream
ffmpeg -re \
  -f lavfi -i "testsrc2=size=1280x720:rate=30" \
  -c:v libx264 -b:v 2M -preset ultrafast -tune zerolatency \
  -c:a aac -b:a 64k \
  -f flv "rtmp://localhost:1935/live/$STREAM_KEY" &
FFMPEG_PID=$!
sleep 10

# Simulate network drop: kill ffmpeg, wait 15s, reconnect
echo "Simulating encoder dropout..."
kill $FFMPEG_PID 2>/dev/null

sleep 15
echo "Reconnecting encoder..."

ffmpeg -re \
  -f lavfi -i "testsrc2=size=1280x720:rate=30" \
  -c:v libx264 -b:v 2M -preset ultrafast -tune zerolatency \
  -c:a aac -b:a 64k \
  -f flv "rtmp://localhost:1935/live/$STREAM_KEY" &
FFMPEG_PID=$!

sleep 20

# Check stream recovered
curl -s "http://localhost:8080/v1/streams/$STREAM_ID" \
  -H "Authorization: Bearer dev-bypass-pilot-token" | jq '{actual_state, last_error}'
# Expected: actual_state="live" (reconciler detected reconnection)

# Check for segment gap in DB
docker exec ct-min-postgres psql -U clippingtool -d clippingtool -c "
  SELECT segment_index, ts_start_time, ts_end_time, duration_secs
  FROM recording_segments
  WHERE stream_id = '$STREAM_ID'
  ORDER BY segment_index DESC
  LIMIT 10;
"

kill $FFMPEG_PID 2>/dev/null || true
```

---

## PHASE 7 — Load / Stress Test (15 min)

Tests the system under concurrent stream load.

```bash
cd clippingtool-infra

# Run live stress test: 5 concurrent streams for 60s
API_URL=http://localhost:8080 \
MTX_URL=http://localhost:9997 \
LIVE_HTTP=true \
STRESS_STREAMS=5 \
STRESS_DURATION=60 \
bash scripts/qa-suite/run-qa-suite.sh

# For harder load testing (if your machine can handle it):
STRESS_STREAMS=10 STRESS_DURATION=120 LIVE_HTTP=true \
  bash scripts/qa-suite/run-qa-suite.sh

# Check CPU/memory during stress
docker stats ct-min-api ct-min-mediamtx ct-min-worker --no-stream
# API: CPU < 50%, Memory < 500MB
# MediaMTX: CPU < 60%, Memory < 200MB
# Worker: CPU < 80%, Memory < 1GB
```

---

## PHASE 8 — Security Boundary Tests (5 min)

```bash
API="http://localhost:8080"

echo "=== Security boundary checks ==="

# 1. JWT-protected route without auth
HTTP=$(curl -s -o /dev/null -w "%{http_code}" $API/v1/streams)
[ "$HTTP" = "401" ] && echo "PASS: unauthenticated → 401" || echo "FAIL: got $HTTP"

# 2. CORS — non-allowlisted origin
HTTP=$(curl -s -o /dev/null -w "%{http_code}" \
  -H "Origin: https://evil.com" \
  -H "Authorization: Bearer dev-bypass-pilot-token" \
  $API/v1/streams)
echo "CORS from evil.com: HTTP $HTTP  (expect 403 or no CORS headers)"

# 3. Node register with wrong token → 401
HTTP=$(curl -s -o /dev/null -w "%{http_code}" \
  -X POST $API/v1/media-nodes-internal/register \
  -H "Authorization: Bearer WRONG" \
  -H "Content-Type: application/json" \
  -d '{"name":"x","region":"local","capacity_streams":10}')
[ "$HTTP" = "401" ] && echo "PASS: wrong node token → 401" || echo "FAIL: got $HTTP"

# 4. Worker register with wrong token → 401
HTTP=$(curl -s -o /dev/null -w "%{http_code}" \
  -X POST $API/v1/workers/register \
  -H "Authorization: Bearer WRONG" \
  -H "Content-Type: application/json" \
  -d '{"pool_type":"copy","region":"local"}')
[ "$HTTP" = "401" ] && echo "PASS: wrong worker token → 401" || echo "FAIL: got $HTTP"

# 5. XSS in stream name → 400
HTTP=$(curl -s -o /dev/null -w "%{http_code}" \
  -X POST $API/v1/streams \
  -H "Authorization: Bearer dev-bypass-pilot-token" \
  -H "Content-Type: application/json" \
  -d "{\"organization_id\":\"$ORG_ID\",\"name\":\"<script>alert(1)</script>\"}")
[ "$HTTP" = "400" ] && echo "PASS: XSS in name → 400" || echo "FAIL: got $HTTP (expected 400)"

# 6. SQL injection attempt in org_id
HTTP=$(curl -s -o /dev/null -w "%{http_code}" \
  -X GET "$API/v1/streams?org_id='; DROP TABLE streams; --" \
  -H "Authorization: Bearer dev-bypass-pilot-token")
echo "SQL injection attempt: HTTP $HTTP  (expect 400 or 200 with no damage)"

# 7. Rate limit hit (send 100 rapid requests)
echo "Testing rate limiting (100 rapid requests)..."
for i in $(seq 1 100); do
  curl -s -o /dev/null $API/health &
done
wait
HTTP=$(curl -s -o /dev/null -w "%{http_code}" $API/health)
echo "After 100 rapid /health requests: HTTP $HTTP  (health is unrated, expect 200)"
```

---

## PHASE 9 — Observability Test (5 min)

```bash
cd clippingtool-infra

# Start Prometheus + Grafana
make observability

sleep 5

# Check Prometheus is scraping
curl -s "http://localhost:9090/api/v1/targets" | jq '.data.activeTargets[] | {job: .labels.job, health}'
# Expected: clippingtool-api=up, clippingtool-media-nodes=unknown (agent metrics port)

# Check alerting rules loaded
curl -s "http://localhost:9090/api/v1/rules" | jq '.data.groups[].name'
# Expected: media_node_health, stream_health, worker_queues, recording_continuity, api_health

# Grafana
echo "Open Grafana: http://localhost:3001  (admin / admin)"
echo "Import dashboard: Prometheus default dashboards"
```

---

## PHASE 10 — Database Tests (5 min)

```bash
PSQL="docker exec ct-min-postgres psql -U clippingtool -d clippingtool"

# Check all 14 migrations applied
$PSQL -c "SELECT version, checksum FROM _sqlx_migrations ORDER BY version;"
# Expected: 14 rows, no nulls

# Check RLS is enabled on key tables
$PSQL -c "
  SELECT tablename, rowsecurity
  FROM pg_tables
  WHERE schemaname = 'public'
    AND tablename IN ('streams','clips','organizations','recording_segments')
  ORDER BY tablename;
"
# Expected: rowsecurity=true for all listed tables

# Check no orphaned jobs in dead-letter queue
docker exec ct-min-redis redis-cli --no-auth-warning -a devpassword \
  LLEN ct:queue:dead-letter
# Expected: 0 (no failed unrecoverable jobs)

# Manual backup test
docker exec ct-min-postgres pg_dump \
  -U clippingtool \
  -d clippingtool \
  --format=custom \
  -f /tmp/test-backup.dump && echo "PASS: pg_dump succeeded"
```

---

## PHASE 11 — Worker Recovery Test (3 min)

```bash
# Simulate worker crash and verify jobs are not lost
docker compose -f docker-compose.minimal.yml stop worker

# Enqueue a clip job (it should sit in Redis)
curl -s -X POST http://localhost:8080/v1/clips \
  -H "Authorization: Bearer dev-bypass-pilot-token" \
  -H "Content-Type: application/json" \
  -d "{\"organization_id\":\"$ORG_ID\",\"stream_id\":\"$STREAM_ID\",\"title\":\"CrashTest\",\"start_time\":\"2024-01-01T00:00:00Z\",\"end_time\":\"2024-01-01T00:01:00Z\"}" | jq .id

# Verify job is still in Redis queue (not lost)
docker exec ct-min-redis redis-cli --no-auth-warning -a devpassword LLEN ct:queue:clip-copy-normal
# Expected: 1 (job waiting)

# Restart worker — it should pick up the queued job
docker compose -f docker-compose.minimal.yml start worker
sleep 15

docker exec ct-min-redis redis-cli --no-auth-warning -a devpassword LLEN ct:queue:clip-copy-normal
# Expected: 0 (job processed after restart)
```

---

## PHASE 12 — Full Stack Shutdown/Restart (2 min)

```bash
cd clippingtool-infra

# Clean shutdown
docker compose -f docker-compose.minimal.yml down

# Restart (data persists in volumes)
docker compose -f docker-compose.minimal.yml up -d
sleep 30
make smoke-test
# Expected: all services healthy, no migration errors on restart
```

---

## Pre-Production Sign-Off Checklist

Before going live, verify each item:

```
STARTUP
[ ] make dev-minimal completes without errors
[ ] make smoke-test shows all 4 services healthy
[ ] All 14 migrations applied with no errors in API logs

STREAM INGEST
[ ] ffmpeg RTMP push is accepted by MediaMTX
[ ] Stream state transitions to "live" within 20s
[ ] HLS playlist is accessible (curl the .m3u8 URL)

RECORDING
[ ] .ts segments appear in /recordings volume
[ ] Segments are reported to API (recording_segments table populated)

CLIPPING
[ ] clip creation via POST /v1/clips succeeds
[ ] Clip job appears in Redis queue
[ ] Worker processes clip (queue depth drops to 0)
[ ] Clip status becomes "completed"

RESILIENCE
[ ] Encoder dropout → actual_state becomes "degraded" within 20s
[ ] Encoder reconnect → actual_state recovers to "live"
[ ] Node heartbeat stale (>90s) → node marked "offline"
[ ] Node heartbeat resumes → node returns to "active"

SECURITY
[ ] Unauthenticated request → 401
[ ] Wrong NODE_API_TOKEN → 401
[ ] Wrong WORKER_API_TOKEN → 401
[ ] XSS in stream name → 400

OBSERVABILITY (production)
[ ] Prometheus scraping API + media nodes
[ ] Alert rules loaded (prometheus.yml + alerts.yml)
[ ] Alertmanager configured with Slack/PagerDuty credentials

DATABASE (production)
[ ] SUPERUSER_DATABASE_URL set to a separate superuser connection
[ ] Daily backup job configured and tested
[ ] Restore test completed on a separate database
[ ] RLS enabled on all tenant tables (verified above)

BEFORE GO-LIVE
[ ] AUTH_DEV_BYPASS=false in production .env
[ ] NODE_API_TOKEN set to a secure random value (≥ 32 chars)
[ ] WORKER_API_TOKEN set to a secure random value (≥ 32 chars)
[ ] CREDENTIAL_ENCRYPTION_KEY set (AES-256-GCM key)
[ ] ALLOWED_ORIGINS set to your exact frontend domain(s)
[ ] SUPABASE_AUTH_JWKS_URL pointing to your real Supabase project
[ ] Firewall: 9997 (MediaMTX API) NOT exposed to internet
[ ] Firewall: 5432 (PostgreSQL) NOT exposed to internet
[ ] Firewall: 6379 (Redis) NOT exposed to internet
[ ] TLS/HTTPS on API (Caddy/Nginx reverse proxy)
[ ] TLS/HTTPS on MediaMTX HLS endpoint
```

---

## Quick Reference — Local Dev Commands

| Command | What it does |
|---------|-------------|
| `make dev-minimal` | Start full local stack |
| `make smoke-test` | Verify services are healthy |
| `make status` | Show service health + registered nodes |
| `make logs` | Tail all container logs |
| `make logs-api` | API logs only |
| `make queue-stats` | Show Redis queue depths |
| `make db-shell` | psql into local Postgres |
| `make redis-cli` | Redis CLI |
| `make observability` | Start Prometheus + Grafana |
| `make dev-clean` | Wipe all volumes and start fresh |
| `bash scripts/qa-suite/run-qa-suite.sh` | Run offline QA suite |
| `LIVE_HTTP=true bash scripts/qa-suite/run-qa-suite.sh` | Run with live HTTP + stress tests |

---

## Troubleshooting — Common Local Environment Errors

### `open //./pipe/dockerDesktopLinuxEngine: The system cannot find the file specified`
* **Cause**: Docker Desktop engine is not running, crashed, or WSL2 VM went to sleep.
* **Resolution**:
  1. Open **Docker Desktop** from Windows Start Menu.
  2. Wait until the whale icon in the Windows taskbar tray turns steady green (Engine running).
  3. Re-run `docker compose up -d --build`.

### WebRTC Black Screen / Port 8889 Unreachable
* **Cause**: MediaMTX uses UDP for WebRTC media packets. If Docker only binds TCP `:8889`, ICE will fail silently.
* **Resolution**: Ensure `8889:8889/udp` is exposed in `docker-compose.yml`. LivePlayer will automatically fall back to HLS (`:8888`) after 3s if UDP is blocked by network or tunnel.

