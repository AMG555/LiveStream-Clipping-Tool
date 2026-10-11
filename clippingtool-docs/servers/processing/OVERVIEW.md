# Processing Plane — Overview

**Role:** Asynchronous video processing — clips, thumbnails, transcoding  
**Software:** FFmpeg + ClippingTool Worker  
**Queue:** Upstash Redis (BLPOP, TCP `rediss://`)  
**Output storage:** Cloudflare R2

---

## What the processing plane does

The processing plane handles all **asynchronous video work**. It never touches
live streams. It picks jobs from Redis queues, runs FFmpeg, and uploads results
to R2.

### Responsibilities

| Job type | Queue | Operation |
|---|---|---|
| `clip_copy` | `ct:queue:clip-copy` | Stream-copy (no re-encode) — fast cheap clips |
| `clip_transcode` | `ct:queue:clip-transcode` | Full decode → filter → encode — transforms |
| `thumbnail` | `ct:queue:thumbnail` | Extract a frame as JPEG |
| `media_processing` | `ct:queue:media-processing` | General asset processing |
| `webhook` | `ct:queue:webhooks` | HTTP webhook delivery |

### What it does NOT do

- ❌ Accept RTMP streams (media plane)
- ❌ Serve APIs (control plane)
- ❌ Read PostgreSQL directly (always calls Rust API for metadata)
- ❌ Hold state — all state is in PostgreSQL and R2

---

## The copy vs transcode distinction

This is the most important cost decision in the processing plane.

### Path A: Stream copy (fast, cheap)

When the clip has no transforms (no crop, no overlay, no resize):

```
NVMe segments (.ts)
        ↓
FFmpeg
        ↓
concat + -c copy   (stream copy — no decode/encode)
        ↓
MP4
        ↓
R2
```

Time: seconds for a 10-minute clip.
CPU cost: near-zero.
**Always use this path when no transform is needed.**

### Path B: Full transcode (slower, expensive)

When the clip needs transforms:

```
NVMe segments (.ts)
        ↓
FFmpeg decode
        ↓
video filter graph (crop / scale / overlay / text)
        ↓
encode (H.264 / H.265)
        ↓
MP4
        ↓
R2
```

Time: 30s–5 minutes depending on length and complexity.
CPU cost: significant (2–4 CPU-minutes per video-minute for 1080p H.264).

The control plane dispatches `clip_copy` jobs by default. Only when the user
requests transforms does it dispatch `clip_transcode`.

---

## Queue architecture

```
Redis
  │
  ├── ct:queue:clip-copy           (high volume, fast jobs)
  ├── ct:queue:clip-transcode      (medium volume, slow/heavy jobs)
  ├── ct:queue:thumbnail           (low volume, very fast)
  ├── ct:queue:media-processing    (general)
  ├── ct:queue:webhooks            (lightweight HTTP calls)
  │
  └── ct:queue:dead-letter         (failed jobs after max retries)
```

### Worker pool specialisation

Each worker process is assigned to one pool type via `WORKER_POOL_TYPE`:

| Pool | Queues consumed | Job type |
|---|---|---|
| `copy` | `clip-copy` | Stream-copy jobs |
| `cpu` | `clip-transcode` | Full transcode jobs |
| `thumbnail` | `thumbnail` | Thumbnail extraction |
| `all` | All queues | Dev/testing only |

**Key design rule:** A CPU transcode worker never steals copy jobs and vice versa.
This prevents a surge of copy requests (fast, cheap) from being blocked by
a long transcode job running on the same worker process.

### Dead letter queue

Jobs that fail after `max_retries` (default: 3) are moved to `ct:queue:dead-letter`.
A separate monitoring process alerts on dead-letter queue depth.

---

## Job lifecycle

```
Rust API (e.g. POST /v1/clips/:id/export)
     │
     ├── INSERT processing_jobs row (status: pending)
     │
     ├── RPUSH job envelope to Redis queue
     │
     └── Return 202 Accepted + job_id

                  (async)

FFmpeg Worker (BLPOP from queue)
     │
     ├── env.attempts += 1
     │
     ├── Download segments from NVMe (via HTTP or NFS mount)
     │
     ├── Run FFmpeg
     │
     ├── Upload output to R2
     │
     ├── POST /v1/jobs/:id/complete to Rust API
     │
     └── (on failure) re-queue with backoff or dead-letter

Rust API (job callback)
     │
     ├── UPDATE processing_jobs SET status='completed'
     │
     └── Publish SSE event to editor browser
```

---

## Multiple editors working simultaneously

The architecture supports unlimited concurrent editors. Each export request
becomes a separate job in Redis:

```
Editor A ──→ clip-copy job #1  ─┐
Editor B ──→ clip-copy job #2  ─┤──→ Redis ──→ Copy workers
Editor C ──→ clip-copy job #3  ─┘
Editor D ──→ transcode job #1  ─┬──→ Redis ──→ CPU workers
Editor E ──→ transcode job #2  ─┘
```

One editor's slow export doesn't block another editor's request.
Each job is processed independently and in parallel (up to worker concurrency).

---

## Retry and backoff

Failed jobs are retried with exponential backoff:

| Attempt | Delay before re-queue |
|---|---|
| 1 → 2 | 5 seconds |
| 2 → 3 | 10 seconds |
| 3 → 4 | 20 seconds |
| > max_retries | Move to dead-letter queue |

The Rust API monitors dead-letter queue depth (via the metrics endpoint) and
alerts if jobs are accumulating.
