# Runbook: Drain an FFmpeg worker

Use this runbook before performing maintenance or decommissioning an FFmpeg worker server.

---

## When to use

- Before upgrading the worker binary
- Before OS maintenance requiring a reboot
- Before decommissioning a worker permanently

---

## What draining does

Setting a worker to `DRAINING`:
1. Redis stops routing new jobs to this worker
2. Currently running jobs **complete normally**
3. Once `active_jobs = 0`, the server is safe to maintain

---

## Step 1 — Identify the worker

```bash
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/internal/workers
```

Note the `id` and `active_jobs` count.

---

## Step 2 — Set worker state to DRAINING

```bash
curl -X PATCH \
  -H "Authorization: Bearer <admin-token>" \
  -H "Content-Type: application/json" \
  -d '{"state": "DRAINING"}' \
  https://api.clippingtool.com/v1/internal/workers/<worker-id>
```

---

## Step 3 — Wait for active jobs to complete

```bash
watch -n 10 "curl -s -H 'Authorization: Bearer <admin-token>' \
  https://api.clippingtool.com/v1/internal/workers/<worker-id> \
  | jq '.active_jobs'"
```

For `clip-copy` jobs: typically completes in seconds.
For `clip-transcode` jobs: may take several minutes per job.

---

## Step 4 — Confirm zero active jobs

```bash
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/internal/workers/<worker-id> | jq '.active_jobs'
# Must be: 0
```

---

## Step 5 — Stop the worker process

```bash
ssh admin@<worker-ip>
sudo systemctl stop clippingtool-worker.service
```

---

## Step 6 — Perform maintenance

Upgrade binary, apply OS updates, reboot, etc.

---

## Step 7 — Return to service

```bash
ssh admin@<worker-ip>
sudo systemctl start clippingtool-worker.service
sudo journalctl -u clippingtool-worker.service -f  # Verify healthy startup
```

Then update state in control plane:

```bash
curl -X PATCH \
  -H "Authorization: Bearer <admin-token>" \
  -H "Content-Type: application/json" \
  -d '{"state": "READY"}' \
  https://api.clippingtool.com/v1/internal/workers/<worker-id>
```

---

## Dead-letter queue check

After bringing the worker back online, check for any jobs that failed during the drain:

```bash
redis-cli -u $REDIS_URL LLEN clip-copy:dead
redis-cli -u $REDIS_URL LLEN clip-transcode:dead
redis-cli -u $REDIS_URL LLEN thumbnail:dead
```

Inspect and requeue as needed via the control plane admin UI.

---

## See also

- [Worker lifecycle](../architecture/ARCHITECTURE.md#26-ffmpeg-worker-lifecycle)
- [Adding a new FFmpeg worker](RUNBOOK-add-ffmpeg-worker.md)
