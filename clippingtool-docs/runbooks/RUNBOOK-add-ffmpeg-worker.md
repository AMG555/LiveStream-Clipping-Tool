# Runbook: Add a new FFmpeg worker

Use this runbook when processing queue depth is consistently high, transcode jobs are slow,
or you want to expand processing capacity in a new region.

---

## Prerequisites

- Access to `clippingtool-infra` repository
- SSH key registered on the target server
- Control plane API token with `worker.register` permission
- Server provisioned (see Terraform in `clippingtool-infra/terraform/`)

---

## Step 1 — Provision the server

```bash
# From clippingtool-infra/
terraform -chdir=terraform/environments/production plan
terraform -chdir=terraform/environments/production apply
```

---

## Step 2 — Run the provisioning script

```bash
./scripts/provision-worker.sh <server-ip> <region>
```

This script will:
1. Apply OS hardening
2. Install FFmpeg with required codec support (see `scripts/install-ffmpeg.sh`)
3. Install Docker
4. Clone `clippingtool-worker` to `/opt/clippingtool/worker`
5. Create `/opt/clippingtool/worker/.env` from the `.env.example` template
6. Enable and start `clippingtool-worker.service`

---

## Step 3 — Configure the worker

```bash
ssh admin@<server-ip>
sudo nano /opt/clippingtool/worker/.env
```

Required values:
```
REDIS_URL=rediss://<redis-host>:6380
WORKER_ID=ff-<region>-<sequence>
WORKER_REGION=eu-west
CONTROL_PLANE_URL=https://api.clippingtool.com
NODE_API_TOKEN=<generate from control plane admin UI>
R2_ACCOUNT_ID=<cloudflare-account-id>
R2_ACCESS_KEY_ID=<r2-access-key>
R2_SECRET_ACCESS_KEY=<r2-secret-key>
R2_BUCKET_NAME=clippingtool-media
FFMPEG_BINARY_PATH=/usr/local/bin/ffmpeg
TEMP_DIR=/tmp/clippingtool
MAX_CONCURRENT_COPY_JOBS=20
MAX_CONCURRENT_TRANSCODE_JOBS=4
LOG_LEVEL=info
```

---

## Step 4 — Verify the worker is running

```bash
sudo systemctl status clippingtool-worker.service
sudo journalctl -u clippingtool-worker.service -f
```

Expected log output:
```
{"level":"INFO","msg":"worker started","worker_id":"ff-eu-west-02","queues":["clip-copy","clip-transcode","thumbnail"]}
{"level":"INFO","msg":"registered with control plane","worker_id":"ff-eu-west-02","state":"READY"}
{"level":"INFO","msg":"heartbeat sent","worker_id":"ff-eu-west-02","state":"READY","active_jobs":0}
```

---

## Step 5 — Verify Redis queue consumption

```bash
# Check queue depths via Redis CLI
redis-cli -u $REDIS_URL LLEN clip-copy
redis-cli -u $REDIS_URL LLEN clip-transcode
```

After adding the worker, queue depths should start decreasing as the new worker picks up jobs.

---

## Step 6 — Verify in the control plane

```bash
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/internal/workers
```

The new worker should appear with `state: "READY"`.

---

## Step 7 — Verify FFmpeg is working

Submit a test thumbnail job and confirm it completes:

```bash
curl -X POST -H "Authorization: Bearer <admin-token>" \
  -d '{"source_path": "org/test/test.mp4", "timestamp_secs": 5, "output_path": "org/test/thumb.jpg"}' \
  https://api.clippingtool.com/v1/internal/jobs/test-thumbnail
```

Check the job completes in the control plane UI or via API.

---

## Rollback

```bash
sudo systemctl stop clippingtool-worker.service
# OR drain first (preferred):
# Set worker state to DRAINING via control plane, wait for active_jobs = 0, then stop
```

---

## See also

- [RUNBOOK-drain-ffmpeg-worker.md](RUNBOOK-drain-ffmpeg-worker.md)
- [FFmpeg capacity planning](../architecture/ARCHITECTURE.md#19-ffmpeg-capacity-planning)
- [Worker lifecycle](../architecture/ARCHITECTURE.md#26-ffmpeg-worker-lifecycle)
