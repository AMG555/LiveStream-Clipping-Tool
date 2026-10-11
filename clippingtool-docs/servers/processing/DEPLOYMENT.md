# Processing Plane — Deployment

---

## Server requirements

### Copy worker (clip-copy pool)

Copy jobs are I/O bound (read segments, concat, mux). Minimal CPU.

| Resource | Minimum | Recommended |
|---|---|---|
| CPU | 4 cores | 8 cores |
| RAM | 8 GB | 16 GB |
| NVMe/SSD | 500 GB | 1 TB (temp workspace) |
| Network | 1 Gbps | 1 Gbps |

A single copy worker can handle 20–50+ concurrent lightweight jobs depending
on segment read speed and R2 upload bandwidth.

### CPU transcode worker (clip-transcode pool)

Transcode jobs are CPU bound.

| Resource | Minimum | Recommended |
|---|---|---|
| CPU | 16 cores | 32 cores |
| RAM | 32 GB | 64 GB |
| NVMe/SSD | 1 TB | 2 TB (temp workspace) |
| Network | 1 Gbps | 1 Gbps |

Start with 4–8 concurrent 1080p transcodes per 16-core server. Benchmark and tune.

### GPU workers (Phase 2 — not in MVP)

Not deployed initially. If transcoding demand grows, add GPU workers and route
`transcode.gpu` queue. CPU workers continue to serve `transcode.cpu`. The
architecture supports mixed CPU/GPU pools via separate queue names.

---

## Prerequisites

| Tool | Version | Purpose |
|---|---|---|
| FFmpeg | 6.0+ | Video processing |
| Rust | 1.75+ | Build `clippingtool-worker` |
| Docker | 24+ | Container runtime |

### Install FFmpeg

```bash
# Ubuntu 22.04
sudo apt update
sudo apt install -y ffmpeg

# Verify
ffmpeg -version
ffprobe -version
```

For GPU transcoding (Phase 2), install FFmpeg with CUDA/NVENC support:
```bash
# Compile from source with --enable-nvenc or use a pre-built package
```

---

## Environment variables

Copy `clippingtool-worker/.env.example` to `.env`.

### Required

```bash
# Redis — TCP only; BLPOP doesn't work with Upstash HTTP REST
REDIS_URL=rediss://default:<password>@<endpoint>.upstash.io:6379

# Control plane API
CONTROL_PLANE_URL=https://api.clippingtool.com
WORKER_API_TOKEN=<secure-token>     # Shared secret with Rust API

# Worker identity
WORKER_REGION=eu-west-1
WORKER_POOL_TYPE=copy               # copy | cpu | thumbnail | all

# FFmpeg paths
FFMPEG_PATH=/usr/bin/ffmpeg
FFPROBE_PATH=/usr/bin/ffprobe

# Temp workspace (NVMe preferred)
WORK_DIR=/tmp/clippingtool

# Cloudflare R2
R2_ACCOUNT_ID=<account-id>
R2_ACCESS_KEY_ID=<access-key-id>
R2_SECRET_ACCESS_KEY=<secret>
R2_BUCKET_NAME=clippingtool-media
```

### Optional

```bash
MAX_CONCURRENCY=8               # Jobs per worker process (default varies by pool)
CONCURRENCY_CLIP_COPY=20        # Overrides MAX_CONCURRENCY for copy pool
CONCURRENCY_TRANSCODE=4         # Overrides for transcode pool
CONCURRENCY_THUMBNAIL=10        # Overrides for thumbnail pool
JOB_LOCK_TTL_SECS=300           # Job lock TTL
MAX_RETRIES=3                   # Retry limit before dead-letter
HEARTBEAT_INTERVAL_SECS=30      # Heartbeat to control plane
RUST_LOG=info,clippingtool_worker=debug
```

---

## Installation

### Build the worker binary

```bash
cd clippingtool-worker
cargo build --release
sudo cp target/release/clippingtool-worker /usr/local/bin/
```

### Create systemd unit

One unit per pool type (copy, cpu, thumbnail). Example for copy pool:

```bash
sudo tee /etc/systemd/system/ct-worker-copy.service > /dev/null <<'EOF'
[Unit]
Description=ClippingTool FFmpeg copy worker
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=ct-worker
Group=ct-worker
EnvironmentFile=/etc/clippingtool/worker-copy.env
ExecStart=/usr/local/bin/clippingtool-worker
Restart=on-failure
RestartSec=10s
LimitNOFILE=65536

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable ct-worker-copy
sudo systemctl start ct-worker-copy
```

Repeat for `ct-worker-cpu.service` with `WORKER_POOL_TYPE=cpu` and
`ct-worker-thumbnail.service` with `WORKER_POOL_TYPE=thumbnail`.

---

## Pool separation per server

**Recommended production layout:**

```
FF-01 (copy server)
  └── ct-worker-copy     (WORKER_POOL_TYPE=copy, MAX_CONCURRENCY=20)

FF-02 (transcode server)
  └── ct-worker-cpu      (WORKER_POOL_TYPE=cpu, MAX_CONCURRENCY=4)
  └── ct-worker-thumbnail (WORKER_POOL_TYPE=thumbnail, MAX_CONCURRENCY=10)
```

You can run multiple pool types on one server (thumbnail + copy, for example)
as long as total concurrency stays within CPU/RAM limits.

---

## Adding a new worker server

Adding a worker is purely additive:

1. Provision server (follow steps above)
2. Set `WORKER_POOL_TYPE` to the pool this server handles
3. Start the worker service
4. The worker automatically starts consuming from its queues via Redis
5. Existing jobs continue on other workers uninterrupted

No changes needed to:
- The control plane
- Existing workers
- Redis (same queues, more consumers)
- The database

---

## Verification

```bash
# Worker is running and connected to Redis
systemctl status ct-worker-copy
journalctl -u ct-worker-copy -f

# Worker logs should show:
# "consumer: Redis connection established"
# "consumer: starting"
# "spawning worker pool consumer"

# Verify worker registered with control plane
curl -s https://api.clippingtool.com/v1/metrics/workers \
  -H "Authorization: Bearer <token>" | jq '.data[] | {pool, state}'
```

---

## Docker Compose (dev only)

```bash
cd clippingtool-infra
make dev-minimal    # single 'all' pool worker (dev convenience)
make dev            # full stack with separate pool workers
```
