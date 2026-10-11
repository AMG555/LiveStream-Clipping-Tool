# Runbook: Getting your first live stream working end-to-end

This runbook walks you through the complete journey from zero to a working live
stream with recording and clip creation. Follow every step in order.

**Time estimate**: 45–90 minutes for a clean first run.

---

## Prerequisites

- Docker and Docker Compose installed
- OBS Studio (or any RTMP encoder) installed
- `curl`, `jq` available in terminal
- A Cloudflare account with R2 enabled (for Phase 1+; local dev can skip)
- The repo checked out: `git clone git@github.com:yourorg/clippingtool-infra.git`

---

## Step 1 — Configure environment

```bash
cd clippingtool-infra
cp .env.example .env
```

Edit `.env`. At minimum for local dev:

```env
POSTGRES_PASSWORD=devpassword
REDIS_PASSWORD=devpassword
NODE_API_TOKEN=dev-node-token
WORKER_API_TOKEN=dev-worker-token

# Auth bypass for local dev (Supabase not needed for initial testing)
AUTH_DEV_BYPASS=true

# R2 (skip for local dev — set to dummy values)
R2_ACCOUNT_ID=local
R2_ACCESS_KEY_ID=local
R2_SECRET_ACCESS_KEY=local
R2_BUCKET_NAME=local

# JWKS URL — required even with AUTH_DEV_BYPASS (won't be called but must be set)
SUPABASE_AUTH_JWKS_URL=https://placeholder.supabase.co/auth/v1/.well-known/jwks.json
SUPABASE_AUTH_AUDIENCE=authenticated
```

---

## Step 2 — Start the minimal stack

```bash
# Start all services
docker compose -f docker-compose.minimal.yml up -d --build

# Watch startup logs
docker compose -f docker-compose.minimal.yml logs -f
```

Wait until you see:
```
ct-min-api   | listening on 0.0.0.0:8080
ct-min-agent | registered with control plane: node_id=...
```

Verify health:

```bash
# API health
curl -s http://localhost:8080/health | jq .
# → {"status":"ok","version":"..."}

# MediaMTX health
curl -s http://localhost:9997/v3/config/global/get | jq .info
# → {"rtmpAddress":":1935","hlsAddress":":8888",...}
```

---

## Step 3 — Create a user and organization

With `AUTH_DEV_BYPASS=true`, any Bearer token is accepted. Use a fake UUID as the token.

```bash
# Set a fake token for dev
TOKEN="dev-bypass-token"

# Create an organization
ORG_ID=$(curl -s -X POST http://localhost:8080/v1/organizations \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"name":"Test Org","slug":"test-org"}' \
  | jq -r '.data.id')

echo "Organization ID: $ORG_ID"
```

---

## Step 4 — Create a stream (channel)

```bash
STREAM_RESPONSE=$(curl -s -X POST http://localhost:8080/v1/streams \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d "{
    \"organization_id\": \"$ORG_ID\",
    \"name\": \"Test Channel\",
    \"enable_recording\": true
  }")

echo "$STREAM_RESPONSE" | jq .

STREAM_ID=$(echo "$STREAM_RESPONSE" | jq -r '.data.id')
STREAM_KEY=$(echo "$STREAM_RESPONSE" | jq -r '.data.stream_key')
RTMP_URL=$(echo "$STREAM_RESPONSE" | jq -r '.data.rtmp_ingest_url')

echo "Stream ID:  $STREAM_ID"
echo "Stream key: $STREAM_KEY"
echo "RTMP URL:   $RTMP_URL"
```

Expected output:
```json
{
  "data": {
    "id": "...",
    "name": "Test Channel",
    "stream_key": "sk_...",
    "rtmp_ingest_url": "rtmp://localhost:1935/live/sk_...",
    "hls_playback_url": "http://localhost:8888/live/sk_.../index.m3u8",
    "actual_state": "idle"
  }
}
```

---

## Step 5 — Start the stream

```bash
curl -s -X POST http://localhost:8080/v1/streams/$STREAM_ID/start \
  -H "Authorization: Bearer $TOKEN" \
  | jq .
```

---

## Step 6 — Push RTMP from OBS or ffmpeg

### Option A: OBS Studio

1. Settings → Stream
2. Service: Custom
3. Server: `rtmp://localhost:1935/live`
4. Stream Key: (the `sk_...` value from Step 4)
5. Click "Start Streaming"

### Option B: ffmpeg (generates a test pattern)

```bash
# Push a test pattern for 60 seconds
ffmpeg -re \
  -f lavfi -i "testsrc2=size=1280x720:rate=30" \
  -f lavfi -i "sine=frequency=440:sample_rate=44100" \
  -c:v libx264 -preset ultrafast -tune zerolatency \
  -b:v 2000k -maxrate 2500k -bufsize 4000k \
  -g 60 -keyint_min 60 \
  -c:a aac -b:a 128k \
  -f flv "rtmp://localhost:1935/live/$STREAM_KEY"
```

---

## Step 7 — Verify stream is live

```bash
# Check stream state
curl -s http://localhost:8080/v1/streams/$STREAM_ID \
  -H "Authorization: Bearer $TOKEN" \
  | jq '.data.actual_state'
# → "live"

# Check recording segments are appearing
curl -s "http://localhost:8080/v1/recordings/segments?stream_id=$STREAM_ID" \
  -H "Authorization: Bearer $TOKEN" \
  | jq '.data | length'
# → should increase every ~60 seconds
```

---

## Step 8 — Play back HLS

```bash
# Get the HLS URL
HLS_URL=$(curl -s http://localhost:8080/v1/streams/$STREAM_ID \
  -H "Authorization: Bearer $TOKEN" \
  | jq -r '.data.hls_playback_url')

echo "HLS URL: $HLS_URL"
# → http://localhost:8888/live/sk_.../index.m3u8
```

**In a browser**: Open `http://localhost:8888/live/sk_.../index.m3u8` with an HLS
player (VLC, or use https://hls-js.netlify.app/demo/).

**With ffplay**:
```bash
ffplay -i "$HLS_URL"
```

---

## Step 9 — Create a clip

Wait at least 2 minutes after starting the stream so you have enough recording
segments to clip from.

```bash
# Get current time for clip boundaries
NOW=$(date -u +"%Y-%m-%dT%H:%M:%SZ")
START=$(date -u -d "2 minutes ago" +"%Y-%m-%dT%H:%M:%SZ" 2>/dev/null \
     || date -u -v-2M +"%Y-%m-%dT%H:%M:%SZ")  # macOS fallback

echo "Clip range: $START → $NOW"

# Create the clip
CLIP_RESPONSE=$(curl -s -X POST http://localhost:8080/v1/clips \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d "{
    \"organization_id\": \"$ORG_ID\",
    \"stream_id\": \"$STREAM_ID\",
    \"title\": \"My First Clip\",
    \"start_time\": \"$START\",
    \"end_time\": \"$NOW\"
  }")

echo "$CLIP_RESPONSE" | jq .

CLIP_ID=$(echo "$CLIP_RESPONSE" | jq -r '.data.id')
JOB_ID=$(echo "$CLIP_RESPONSE" | jq -r '.data.processing_job_id')

echo "Clip ID: $CLIP_ID"
echo "Job ID:  $JOB_ID"
```

---

## Step 10 — Wait for clip processing

The clip creation enqueues a job in Redis. The FFmpeg worker picks it up and
processes it. Monitor job status:

```bash
# Poll job status (runs every 5 seconds)
while true; do
  STATUS=$(curl -s http://localhost:8080/v1/jobs/$JOB_ID \
    -H "Authorization: Bearer $TOKEN" \
    | jq -r '.data.status')
  echo "$(date +%H:%M:%S) Job status: $STATUS"
  if [ "$STATUS" = "completed" ] || [ "$STATUS" = "failed" ]; then
    break
  fi
  sleep 5
done
```

On completion:
```
12:34:45 Job status: queued
12:34:50 Job status: running
12:35:02 Job status: completed
```

---

## Step 11 — Download the clip

```bash
# Get clip download URL (signed R2 URL)
DOWNLOAD_URL=$(curl -s http://localhost:8080/v1/clips/$CLIP_ID \
  -H "Authorization: Bearer $TOKEN" \
  | jq -r '.data.download_url')

echo "Download URL: $DOWNLOAD_URL"

# Download it
curl -L "$DOWNLOAD_URL" -o my-first-clip.mp4

# Verify
ffprobe -v quiet -print_format json -show_format my-first-clip.mp4 | jq .format.duration
```

---

## Step 12 — Stop the stream

```bash
curl -s -X POST http://localhost:8080/v1/streams/$STREAM_ID/stop \
  -H "Authorization: Bearer $TOKEN" \
  | jq .
```

---

## Troubleshooting

### Stream not appearing as "live"

Check the reconciler is running:
```bash
docker logs ct-min-api 2>&1 | grep -i reconcil
```

Check MediaMTX sees the stream:
```bash
curl -s http://localhost:9997/v3/paths/list | jq '.items[].name'
```

Check the media agent is heartbeating:
```bash
docker logs ct-min-media-agent 2>&1 | tail -20
```

### Recording segments not appearing

Check the segment reporter in the agent:
```bash
docker logs ct-min-media-agent 2>&1 | grep -i segment
```

Check recording directory has `.ts` files:
```bash
docker exec ct-min-mediamtx ls -la /recordings/
```

### Clip job stuck in "queued"

Check the worker is running:
```bash
docker logs ct-min-worker 2>&1 | tail -20
```

Check Redis queue depth:
```bash
docker exec ct-min-redis redis-cli --no-auth-warning -a devpassword LLEN ct:queue:clip-copy-high
```

### API returns 401

If `AUTH_DEV_BYPASS=true` is set, verify the env was applied:
```bash
docker exec ct-min-api env | grep AUTH_DEV_BYPASS
```

If it shows `false`, rebuild:
```bash
docker compose -f docker-compose.minimal.yml up -d --build api
```

---

## What you've just verified

- ✅ MediaMTX receives RTMP and serves HLS
- ✅ Media agent registers and heartbeats with the control plane
- ✅ Recording segments are indexed in PostgreSQL
- ✅ Clip creation enqueues a job in Redis
- ✅ FFmpeg worker processes the job
- ✅ Output is stored (locally or in R2)
- ✅ Job status is tracked and queryable
- ✅ The entire core loop works end-to-end

This is Milestone 1. Now you're ready for production.

---

## Next steps

- [Deploy to production](RUNBOOK-deploy-api.md)
- [Add a media node](RUNBOOK-add-media-node.md)
- [Configure YouTube/Facebook forwarding](../architecture/MVP_GUIDE.md#phase-1)
- [Set up multi-tenancy testing](../architecture/MVP_GUIDE.md#11-the-multi-tenancy-must-haves)
