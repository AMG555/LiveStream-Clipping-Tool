# Interfaces — clippingtool-worker

---

## Consumes

### Redis queues

| Queue | Message type | Max concurrency |
|---|---|---|
| `clip-copy` | `ClipCopyJob` (see `clippingtool-types`) | `MAX_CONCURRENT_COPY_JOBS` |
| `clip-transcode` | `ClipTranscodeJob` | `MAX_CONCURRENT_TRANSCODE_JOBS` |
| `thumbnail` | `ThumbnailJob` | 10 |
| `media-processing` | `MediaProcessingJob` | 5 |
| `publishing` | `PublishingJob` | 10 |

All messages are JSON-serialized using the schemas in `clippingtool-types`.

Dead-letter queues: `{queue-name}:dead` — failed jobs after max attempts.

---

## Depends on

### Redis
- **Variable:** `REDIS_URL`
- **Usage:** BLPOP (blocking pop) from all queues; push to dead-letter on failure

### Cloudflare R2
- **Variables:** `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`, `R2_BUCKET_NAME`
- **Usage:** Download source segments; upload processed outputs

### Control plane API (inbound callbacks)
- **Variable:** `CONTROL_PLANE_URL`, `NODE_API_TOKEN`
- **Calls made:**
  - `POST {CONTROL_PLANE_URL}/v1/internal/workers/{WORKER_ID}/register` — on startup
  - `POST {CONTROL_PLANE_URL}/v1/internal/workers/{WORKER_ID}/heartbeat` — every 30s
  - `POST {CONTROL_PLANE_URL}/v1/internal/jobs/{job_id}/complete` — on job success
  - `POST {CONTROL_PLANE_URL}/v1/internal/jobs/{job_id}/fail` — on job failure

### FFmpeg binary
- **Variable:** `FFMPEG_BINARY_PATH`
- **Usage:** Spawned as a child process per job (not a persistent daemon)
- FFmpeg arguments are always passed as explicit argv — never shell-interpolated

---

## Writes to R2

Output path patterns:
```
org/{organization_id}/clips/{clip_id}/v{version}/output.mp4   — clip outputs
org/{organization_id}/thumbnails/{asset_id}/{size}.jpg         — thumbnails
org/{organization_id}/assets/{asset_id}/processed.mp4          — processed assets
```

---

## Exposes

- **No inbound ports.** Workers are outbound-only.
- The control plane calls back to workers only via Redis queue messages — not via HTTP.
