# Processing Plane — Capacity Planning

---

## MVP starting point (Vultr Mumbai)

**Start here. Do not over-provision day one.**

For 3–4 concurrent streams with live clipping, cropping, watermarking, and
vertical conversion, the right MVP spec is:

```
Vultr High Performance AMD — Mumbai
────────────────────────────────────
CPU:       4 vCPU
RAM:       8 GB
Storage:   180 GB NVMe  (scratch space only — not permanent media storage)
Network:   6 TB bandwidth / 1 Gbps
Region:    Mumbai (or your closest region)
OS:        Ubuntu 24.04 LTS
Cost:      ~$48/month
```

**Start with 1 worker only.** Build it as a stateless queue consumer so it
can scale to 2, 3, N workers later — without redesigning anything.

### Why 4 vCPU is a reasonable starting point

At MVP scale, FFmpeg does mostly:

| Operation | CPU cost |
|---|---|
| Stream copy (no encode) | Near-zero — I/O bound |
| Crop + scale + watermark + H.264 encode | Heavy — 2–4 cores per job |
| Subtitle burn-in | Adds ~20% overhead on top of encode |
| Vertical (9:16) conversion | Same as crop + scale |
| Thumbnail extraction | < 0.5 cores, ~1s |

With 4 vCPU and `veryfast` preset:
- **1 concurrent 1080p full transcode** (copy + crop + watermark + encode)
- **2–3 concurrent stream-copy clips** (no encode, I/O bound)

If benchmark shows 4 vCPU is insufficient for your job mix, upgrade to
**8 vCPU / 16 GB** on the same Vultr plan before adding a second worker.

### The stateless worker model

The FFmpeg worker is fully disposable. It holds zero application state:

```
Redis (job queue)
      │
      ▼
FFmpeg Worker
      │
  1. BLPOP job from queue
  2. Download source segments (from NVMe via HTTP, or R2)
  3. Write to /tmp/clippingtool/job-<id>/
  4. Run FFmpeg pipeline
  5. Upload result to R2
  6. POST success/failure to Rust API
  7. Delete /tmp/clippingtool/job-<id>/
  8. BLPOP next job
      │
      ▼
    R2 (output)
```

The 180 GB NVMe is **scratch space only** — not a media library.
All finished clips go to R2. The worker can be reprovisioned, restarted,
or replaced at any time without losing data.

### Scaling path (no architecture changes required)

```
MVP:
  FFmpeg-1  (4 vCPU / 8 GB)

When queue depth grows:
  FFmpeg-1  (4 vCPU / 8 GB)
  FFmpeg-2  (4 vCPU / 8 GB)
  FFmpeg-3  (4 vCPU / 8 GB)

Eventually, if transcode demand justifies it:
  FFmpeg-copy-1  (4 vCPU / 8 GB — copy pool)
  FFmpeg-cpu-1   (8 vCPU / 16 GB — transcode pool)
```

No redesign needed at any step. The Redis queue and stateless worker
model supports all of these topologies identically.

---

## Copy worker capacity

Copy jobs (stream-copy / remux) are I/O bound, not CPU bound.
A single copy worker can handle many concurrent jobs.

### Throughput estimate

| Limiting factor | Capacity |
|---|---|
| R2 upload bandwidth (1 Gbps link) | ~50+ concurrent 4 Mbps upload streams |
| NVMe segment read (1 GB/s read) | ~30+ concurrent 4-Mbps-segment reads |
| FFmpeg process overhead | Negligible for stream copy |

**Starting point:** 20–30 concurrent copy jobs per copy worker server.

### When to add a copy worker

- Queue depth of `ct:queue:clip-copy` sustained > 50 jobs
- P99 clip completion time exceeds SLA
- Copy worker CPU or network I/O consistently > 70%

---

## CPU transcode worker capacity

Transcode jobs are CPU bound (decode + filter + encode).

### Concurrency formula

```
Safe concurrent transcodes ≈ vCPU_count / 4   (for 1080p H.264, medium preset)
```

Examples:

| Server | vCPU | Safe concurrent 1080p transcodes |
|---|---|---|
| Small | 8 | 2 |
| Medium | 16 | 4 |
| Large | 32 | 8 |
| XL | 64 | 16 |

These are starting points. Run benchmark transcodes and monitor CPU usage:
- Stay below 70% sustained CPU to maintain consistent latency
- Higher presets (slower/better quality) use more CPU per job

### FFmpeg preset vs throughput

| FFmpeg preset | CPU per transcode | Concurrent @ 16 cores |
|---|---|---|
| `ultrafast` | ~1 core | 12+ |
| `veryfast` | ~2 cores | 6–8 |
| `fast` (recommended) | ~3–4 cores | 3–4 |
| `medium` | ~6 cores | 2 |
| `slow` | ~10+ cores | 1–2 |

Default: `veryfast` for good quality/speed balance.

---

## Thumbnail worker capacity

Thumbnail jobs extract one frame from a video.
They are very fast (< 2s each) and barely use CPU.

```
10–20 concurrent thumbnail jobs per single server
```

Thumbnails can share a server with the copy pool.

---

## Scaling model

Workers scale independently from media nodes and the API:

```
           SCALE INDEPENDENTLY

    ┌──────────────────────┐
    │  Copy Workers         │
    │  FF-copy-01           │
    │  FF-copy-02   +N →   │
    └──────────────────────┘

    ┌──────────────────────┐
    │  CPU Transcode Workers│
    │  FF-cpu-01            │
    │  FF-cpu-02    +N →   │
    └──────────────────────┘

    ┌──────────────────────┐
    │  Thumbnail Workers    │
    │  (shared with copy)   │
    └──────────────────────┘
```

You don't need to add one FFmpeg server every time you add one MediaMTX node.
They scale according to their own workload:
- Media nodes scale with active stream count
- Copy workers scale with clip request volume
- Transcode workers scale with transform export demand

---

## GPU workers (Phase 2)

Not deployed in MVP. Add when CPU transcoding becomes the bottleneck:

```
CPU workers:   ct:queue:transcode.cpu   (existing)
GPU workers:   ct:queue:transcode.gpu   (new)
```

The control plane dispatches to `transcode.gpu` when a GPU worker is
available and the job benefits from GPU acceleration. CPU workers continue
serving `transcode.cpu` — no disruption to existing work.

GPU hardware options to evaluate:
- Vultr GPU instances (NVIDIA A16, A40 where available in region)
- Benchmark cost per transcode-hour vs CPU before committing

---

## Recommended initial layout

### MVP (3–4 streams, Vultr Mumbai)

```
FF-01 — all pools, single worker
  WORKER_POOL_TYPE=all          (handles copy + transcode + thumbnail)
  MAX_CONCURRENCY=4
  Spec: 4 vCPU / 8 GB / 180 GB NVMe / Vultr Mumbai / ~$48/month
```

This is your day-one setup. One server, one worker, all job types.
Monitor `ct:queue:clip-transcode` depth and `ct:queue:clip-copy` depth.

### Growth (8–20 streams)

```
FF-copy-01  — copy + thumbnail
  WORKER_POOL_TYPE=copy         (concurrency=8)
  Spec: 4 vCPU / 8 GB / 180 GB NVMe

FF-cpu-01   — transcode
  WORKER_POOL_TYPE=cpu          (concurrency=2)
  Spec: 8 vCPU / 16 GB / 360 GB NVMe
```

### Scale (20+ streams, dedicated pools)

```
FF-copy-01 + FF-copy-02   (WORKER_POOL_TYPE=copy,  concurrency=20 each)
FF-cpu-01                 (WORKER_POOL_TYPE=cpu,   concurrency=4–8)
FF-thumb-01               (WORKER_POOL_TYPE=thumbnail, concurrency=10)
  Spec (copy/thumb): 16 core / 32 GB / 1 TB NVMe
  Spec (cpu): 32 core / 64 GB / 2 TB NVMe
```

---

## Provider recommendation

### Vultr — All regions

```
Vultr High Performance AMD:
  - 4 vCPU / 8 GB / 180 GB NVMe:   ~$48/month   ← MVP start
  - 8 vCPU / 16 GB / 320 GB NVMe:  ~$96/month   ← first upgrade
  - 16 vCPU / 32 GB / 640 GB NVMe: ~$192/month  ← CPU-heavy transcode pool
```

Vultr has data centres in Mumbai which gives the lowest latency to Indian
broadcasters and viewers. Autoscaling uses the Vultr Cloud API directly
(see Phase 2 autoscaling spec) — no Kubernetes required.

**Benchmark before committing.** Wall-clock transcode time matters more than
raw GHz or core count. Run your actual FFmpeg commands against test clips
and measure throughput before deciding the production spec.
