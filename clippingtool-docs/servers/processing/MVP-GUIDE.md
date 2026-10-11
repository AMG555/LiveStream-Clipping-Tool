# Processing Plane — MVP Guide (Vultr Mumbai)

Step-by-step guide to deploy your first FFmpeg worker on Vultr Mumbai
for 3–4 concurrent streams.

---

## What you're deploying

```
Vultr High Performance AMD — Mumbai
────────────────────────────────────
CPU:       4 vCPU
RAM:       8 GB
Storage:   180 GB NVMe  (scratch space — not permanent storage)
Network:   6 TB bandwidth / 1 Gbps
Cost:      ~$48/month
```

One worker, all job types (`WORKER_POOL_TYPE=all`), max 4 concurrent jobs.

This single server handles:
- Stream-copy clips (fast, near-zero CPU)
- Full transcode clips (crop + scale + watermark + H.264)
- Thumbnail extraction
- Webhook delivery

---

## The stateless model — why it matters

The worker has zero application state. After every job:

```
/tmp/clippingtool/job-<id>/  →  deleted
R2/org/<org-id>/clips/...    →  permanent output
```

This means:
- The server can be **rebooted, replaced, or destroyed** without losing data
- Adding a second worker is just running the provision script again on a new server
- No database migration, no Redis changes, no API changes

---

## Step 1 — Provision the Vultr instance

1. Log in to [Vultr Console](https://my.vultr.com)
2. Click **Deploy Server**
3. Choose:
   - **Type:** Cloud Compute — High Performance
   - **CPU/RAM:** 4 vCPU / 8 GB
   - **Location:** Mumbai (India)
   - **OS:** Ubuntu 24.04 LTS x64
   - **SSH Key:** Upload your public key
4. Click **Deploy Now**
5. Wait ~60 seconds for the instance to boot
6. Note the instance's **public IP**

---

## Step 2 — Run the provision script

```bash
cd clippingtool-infra

# Provision with pool type "all" (MVP — one worker for everything)
./scripts/provision-worker.sh <server-ip> ap-south-1 all
```

The script:
1. Hardens the OS (UFW firewall, SSH key-only)
2. Installs FFmpeg and libavcodec-extra
3. Creates the `clippingtool` system user
4. Creates `/tmp/clippingtool` as the scratch workspace
5. Clones and builds the worker binary
6. Installs a systemd unit (`clippingtool-worker`)

---

## Step 3 — Fill in secrets

SSH into the server and edit the `.env`:

```bash
ssh root@<server-ip>
nano /opt/clippingtool/worker/.env
```

Required secrets:

```bash
WORKER_ID=mumbai-worker-01          # unique name for this instance
REDIS_URL=rediss://:<password>@<upstash-endpoint>.upstash.io:6379
WORKER_API_TOKEN=<from-control-plane-config>
R2_ACCOUNT_ID=<cloudflare-account-id>
R2_ACCESS_KEY_ID=<r2-access-key-id>
R2_SECRET_ACCESS_KEY=<r2-secret-access-key>
R2_BUCKET_NAME=clippingtool-prod
```

The `REDIS_URL` must be a TCP URL (`redis://` or `rediss://`).
Do NOT use the Upstash HTTP REST URL — BLPOP requires a TCP connection.

---

## Step 4 — Start the worker

```bash
systemctl start clippingtool-worker
journalctl -u clippingtool-worker -f
```

Expected output:
```
INFO  clippingtool_worker: starting worker pool=all region=ap-south-1
INFO  clippingtool_worker::queues: consumer: Redis connection established label=all
INFO  clippingtool_worker::queues: consumer: starting queues=["ct:queue:clip-copy", "ct:queue:clip-transcode", "ct:queue:thumbnail", "ct:queue:webhooks"]
INFO  clippingtool_worker::queues: consumer: starting queues=["ct:queue:webhooks"] label=webhooks
INFO  clippingtool_worker::lifecycle: heartbeat registered worker_id=mumbai-worker-01
```

---

## Step 5 — Verify end-to-end

1. In the ClippingTool app, create a clip from a live stream
2. Watch the worker logs: you should see the job being picked up and processed
3. Verify the output appears in R2: `org/<org-id>/clips/<clip-id>/output.mp4`
4. Check the worker shows in the metrics API:

```bash
curl -s https://api.clippingtool.com/v1/metrics/workers \
  -H "Authorization: Bearer <admin-token>" | jq '.data[] | {pool, state, worker_id}'
```

---

## FFmpeg benchmark — establish real capacity

Before setting final concurrency limits, benchmark your actual pipeline:

```bash
# On the worker server: measure how long one typical job takes
time ffmpeg \
  -i /path/to/test-segment.ts \
  -vf "crop=1080:1920:420:0,scale=1080:1920" \
  -c:v libx264 -preset veryfast -crf 23 \
  -c:a aac -b:a 128k \
  -movflags +faststart \
  /tmp/test-output.mp4

# Monitor CPU during the job:
watch -n 1 'top -bn1 | head -5'
```

If 1 transcode job uses 3–4 of your 4 vCPUs:
- Keep `CONCURRENCY_TRANSCODE=1`
- But stream-copy jobs can run at `CONCURRENCY_CLIP_COPY=3–4` simultaneously

If transcode is faster than expected (< 2 CPUs):
- You may be able to raise `MAX_CONCURRENCY=6` cautiously

---

## Scaling: when to add a second worker

Monitor these signals:

```bash
# Queue depth (run from any machine with Redis access)
redis-cli -u "$REDIS_URL" LLEN ct:queue:clip-transcode
redis-cli -u "$REDIS_URL" LLEN ct:queue:clip-copy

# Or via API
curl -s https://api.clippingtool.com/v1/metrics/queues \
  -H "Authorization: Bearer <token>" | jq '.data'
```

Add a second worker when:
- Queue depth of `clip-transcode` is consistently > 5 jobs
- P99 clip export time exceeds your SLA
- CPU sustained > 70% for > 10 minutes

To add a second worker:

```bash
# Provision a new Vultr instance (same spec)
# Then run:
./scripts/provision-worker.sh <new-server-ip> ap-south-1 all
```

Redis automatically distributes jobs between all workers.
No other changes required.

---

## Pool separation (when you outgrow "all")

When you have enough volume to justify dedicated pool servers:

```bash
# Worker-1: copy + thumbnail (stays cheap/fast)
./scripts/provision-worker.sh <ip-1> ap-south-1 copy

# Worker-2: CPU transcode (bigger server if needed)
./scripts/provision-worker.sh <ip-2> ap-south-1 cpu
```

Update `MAX_CONCURRENCY` in each worker's `.env`:
```bash
# copy server (4 vCPU):
WORKER_POOL_TYPE=copy
CONCURRENCY_CLIP_COPY=8

# cpu server (8 vCPU):
WORKER_POOL_TYPE=cpu
CONCURRENCY_TRANSCODE=2
```

---

## Terraform (optional — for reproducible provisioning)

```bash
cd clippingtool-infra/terraform/providers/vultr/worker

terraform init
terraform apply \
  -var="vultr_api_key=<your-vultr-key>" \
  -var="region=bom" \
  -var="server_count=1" \
  -var="ssh_key_id=<your-ssh-key-id>"
```

After `terraform apply` outputs the IP, run the provision script:
```bash
./scripts/provision-worker.sh <terraform-output-ip> ap-south-1 all
```

---

## Cost summary

| Stage | Servers | Monthly cost |
|---|---|---|
| MVP | 1 × 4vCPU/8GB | ~$48 |
| Growth | 2 × 4vCPU/8GB | ~$96 |
| Dedicated pools | 1 copy + 1 cpu (8vCPU) | ~$144 |
| Full scale | 3 copy + 2 cpu | ~$336 |

All prices approximate for Vultr Mumbai High Performance AMD.
