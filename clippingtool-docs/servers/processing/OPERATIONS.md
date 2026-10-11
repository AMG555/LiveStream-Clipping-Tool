# Processing Plane — Operations

---

## Worker lifecycle

### Start / stop

```bash
# Start
sudo systemctl start ct-worker-copy
sudo systemctl start ct-worker-cpu
sudo systemctl start ct-worker-thumbnail

# Stop (graceful)
sudo systemctl stop ct-worker-copy    # sends SIGTERM → drains in-flight jobs
```

### Graceful drain

The worker handles `SIGTERM` gracefully:
1. Stops calling BLPOP (no new jobs picked up)
2. Waits for all in-flight jobs to complete (up to their own timeouts)
3. Exits

The systemd unit sends `SIGTERM` on stop. In-flight jobs finish.
No jobs are lost — they were popped from Redis when they started;
if the worker crashes without completing them, the job remains in the
`processing_jobs` table as `processing` state and will be re-queued
by the reconciler after a TTL expires.

---

## Adding a new worker server

```bash
# 1. Provision server (see DEPLOYMENT.md)
# 2. Set WORKER_POOL_TYPE in .env
# 3. Start worker services
sudo systemctl start ct-worker-copy

# 4. Verify it's consuming jobs
journalctl -u ct-worker-copy -f
# Look for: "consumer: Redis connection established"
# Look for: "consumer: starting"
# When a job arrives: "consumer: processing job"
```

No changes to existing workers, control plane, or media nodes.
Redis automatically distributes jobs to all consumers on the same queue.

---

## Monitoring

### Queue depth

```bash
# Check Redis queue depths (requires redis-cli)
redis-cli -u rediss://... LLEN ct:queue:clip-copy
redis-cli -u rediss://... LLEN ct:queue:clip-transcode
redis-cli -u rediss://... LLEN ct:queue:dead-letter

# Or via the metrics API
curl -s https://api.clippingtool.com/v1/metrics/queues \
  -H "Authorization: Bearer <token>" | jq '.data'
```

### Worker status

```bash
# System view
systemctl status ct-worker-copy
journalctl -u ct-worker-copy -n 100

# Control plane view
curl -s https://api.clippingtool.com/v1/metrics/workers \
  -H "Authorization: Bearer <token>" | jq '.data'
```

### Key log patterns

| Log message | Meaning | Action |
|---|---|---|
| `"consumer: Redis connection established"` | Worker healthy | Normal |
| `"consumer: BLPOP error — reconnecting"` | Redis blip | Monitor — usually auto-recovers |
| `"job failed"` with `attempt < max_retries` | Transient failure | Will retry — monitor |
| `"job exhausted retries"` | Job dead-lettered | Investigate — check dead-letter queue |
| `"consumer: all jobs drained — exiting"` | Graceful shutdown complete | Normal on SIGTERM |

### Dead letter queue

Jobs land in `ct:queue:dead-letter` after exhausting retries.
Monitor its depth:

```bash
redis-cli -u rediss://... LLEN ct:queue:dead-letter
```

To inspect a failed job:

```bash
redis-cli -u rediss://... LRANGE ct:queue:dead-letter 0 0 | jq .
```

To re-queue a dead-letter job manually (after fixing the root cause):

```bash
# Pop from dead-letter and push back to the appropriate queue
JOB=$(redis-cli -u rediss://... LPOP ct:queue:dead-letter)
# Edit attempts/max_retries if needed, then:
redis-cli -u rediss://... RPUSH ct:queue:clip-copy "$JOB"
```

---

## Temporary file cleanup

Workers create temp files in `WORK_DIR` (default `/tmp/clippingtool`).
Files are cleaned up after each job. If a worker crashes mid-job, orphaned
temp files may accumulate.

```bash
# Check temp disk usage
du -sh /tmp/clippingtool/

# Clean up files older than 2 hours (jobs shouldn't take longer)
find /tmp/clippingtool -type f -mmin +120 -delete
```

Consider adding a cron job:
```bash
# /etc/cron.d/ct-worker-cleanup
*/30 * * * * ct-worker find /tmp/clippingtool -type f -mmin +120 -delete
```

---

## Updating the worker binary

Workers can be updated with zero job loss:

```bash
# 1. Build new binary
cd clippingtool-worker
cargo build --release

# 2. Copy binary (don't replace the running one — copy to staging location)
sudo cp target/release/clippingtool-worker /usr/local/bin/clippingtool-worker.new

# 3. Swap binary and restart (systemd handles graceful stop)
sudo mv /usr/local/bin/clippingtool-worker.new /usr/local/bin/clippingtool-worker
sudo systemctl restart ct-worker-copy

# 4. Verify
journalctl -u ct-worker-copy -f
```

In-flight jobs on the old worker continue until completion (graceful drain).
New jobs go to the new binary immediately.

---

## FFmpeg version update

```bash
# Check current version
ffmpeg -version

# Update (Ubuntu)
sudo apt update && sudo apt upgrade ffmpeg

# Restart workers to pick up new binary
sudo systemctl restart ct-worker-copy ct-worker-cpu ct-worker-thumbnail

# Verify
journalctl -u ct-worker-copy -f   # Should start cleanly
```

If a new FFmpeg version changes command-line syntax, update the FFmpeg
builder in `clippingtool-worker/src/ffmpeg/builder.rs` and redeploy.

---

## Troubleshooting

### Worker won't connect to Redis

```bash
journalctl -u ct-worker-copy -f
# "consumer: Redis connection failed"

# Check REDIS_URL
# - Must be TCP (redis:// or rediss://)
# - Not HTTP REST URL
# - Test connectivity: redis-cli -u $REDIS_URL ping
```

### Jobs stuck in "processing" state

If a worker crashed mid-job, the `processing_jobs` row stays in `processing`
state. The reconciler will re-queue jobs that have been `processing` for longer
than `JOB_LOCK_TTL_SECS` (default 300s).

Check for stale jobs:
```sql
SELECT id, job_type, status, attempts, updated_at
FROM processing_jobs
WHERE status = 'processing'
  AND updated_at < NOW() - INTERVAL '10 minutes'
ORDER BY updated_at;
```

### High dead-letter queue depth

Common causes:
- FFmpeg not found at `FFMPEG_PATH`
- `WORK_DIR` disk full
- R2 credentials wrong / expired
- Segment file not found on NVMe (segment may have been archived)
- Network error to R2

Check the job payload in dead-letter for the error message:
```bash
redis-cli -u rediss://... LRANGE ct:queue:dead-letter 0 10 | jq '.[].error'
```
