# Processing Plane — Configuration Reference

Full reference for every environment variable read by `clippingtool-worker`.

---

## Connection

| Variable | Required | Default | Description |
|---|---|---|---|
| `REDIS_URL` | ✅ | — | Redis TCP URL. **Must be `redis://` or `rediss://` — not HTTP REST.** |
| `CONTROL_PLANE_URL` | ✅ | — | Base URL of the Rust API. |
| `WORKER_API_TOKEN` | ✅ | — | Bearer token used to authenticate callbacks to the API. |

### Critical: Redis TCP only

```
✅ rediss://default:password@endpoint.upstash.io:6379
❌ https://endpoint.upstash.io/pipeline  (HTTP REST — BLPOP not supported)
```

BLPOP requires a persistent TCP connection. Upstash's HTTP REST endpoint does
not support blocking commands. If you use Upstash, always use the TCP endpoint.

---

## Worker identity

| Variable | Required | Default | Description |
|---|---|---|---|
| `WORKER_REGION` | No | `default` | Region label for placement and monitoring. |
| `WORKER_POOL_TYPE` | ✅ | `copy` | `copy` / `cpu` / `thumbnail` / `publishing` / `all` |

### WORKER_POOL_TYPE

This is the most important configuration setting. It determines which Redis queues
this worker process consumes via BLPOP:

| Value | Queues consumed | Typical server |
|---|---|---|
| `copy` | `clip-copy-high`, `clip-copy-normal`, `clip-copy-low` | Copy/remux node |
| `cpu` | `clip-transcode` | CPU-heavy transcode server (16–32 cores) |
| `thumbnail` | `thumbnail` | Light/shared server |
| `publishing` | `ct:queue:publishing` | Publishing node (RTMP push jobs) |
| `all` | All queues | **MVP single-worker mode** — `WORKER_POOL_TYPE=all` |

**MVP recommendation:** For the first Vultr node, use `WORKER_POOL_TYPE=all` with
`MAX_CONCURRENCY=4`. This runs copy, transcode, thumbnail, and publishing from one process.
Scale to dedicated pool types once queue depths justify it.

---

## FFmpeg

| Variable | Required | Default | Description |
|---|---|---|---|
| `FFMPEG_PATH` | No | `ffmpeg` | Absolute path to FFmpeg binary. |
| `FFPROBE_PATH` | No | `ffprobe` | Absolute path to ffprobe binary. |
| `WORK_DIR` | No | `/tmp/clippingtool` | Temp workspace for intermediate files. NVMe preferred. |

### WORK_DIR performance

FFmpeg writes large intermediate files during processing. Put `WORK_DIR` on:
- **NVMe or fast SSD** — avoids I/O bottleneck on the temp workspace
- A path with sufficient free space (at least 2× the max expected output file size)
- A path that is cleaned up on failure (the worker handles cleanup)

---

## Concurrency

| Variable | Required | Default | Description |
|---|---|---|---|
| `MAX_CONCURRENCY` | No | pool default | Max concurrent jobs in this process. |
| `CONCURRENCY_CLIP_COPY` | No | 20 | Overrides `MAX_CONCURRENCY` for copy pool. |
| `CONCURRENCY_TRANSCODE` | No | 4 | Overrides for transcode pool. |
| `CONCURRENCY_THUMBNAIL` | No | 10 | Overrides for thumbnail pool. |

### Concurrency guidelines

Copy jobs are I/O bound — high concurrency is safe:
```
WORKER_POOL_TYPE=copy
MAX_CONCURRENCY=20   # or CONCURRENCY_CLIP_COPY=20
```

Transcode jobs are CPU bound — keep concurrency ≤ (vCPU / 2):
```
WORKER_POOL_TYPE=cpu
MAX_CONCURRENCY=4    # on a 16-core server
```

Running too many concurrent transcodes causes CPU saturation, which slows
all jobs rather than increasing throughput.

---

## Reliability

| Variable | Required | Default | Description |
|---|---|---|---|
| `MAX_RETRIES` | No | `3` | Max retry attempts before dead-letter. |
| `JOB_LOCK_TTL_SECS` | No | `300` | Job lock duration (prevents duplicate processing). |
| `HEARTBEAT_INTERVAL_SECS` | No | `30` | How often to POST heartbeat to control plane. |

---

## Cloudflare R2

| Variable | Required | Default | Description |
|---|---|---|---|
| `R2_ACCOUNT_ID` | ✅ | — | Cloudflare account ID |
| `R2_ACCESS_KEY_ID` | ✅ | — | R2 API token access key |
| `R2_SECRET_ACCESS_KEY` | ✅ | — | R2 API token secret |
| `R2_BUCKET_NAME` | ✅ | — | R2 bucket name |

Workers upload all processed outputs (clips, thumbnails) to R2.
The R2 key is always prefixed with the organization namespace:
`org/<org-id>/clips/<clip-id>/output.mp4`

---

## Observability

| Variable | Required | Default | Description |
|---|---|---|---|
| `RUST_LOG` | No | `info` | Tracing log level. Example: `info,clippingtool_worker=debug` |

---

## Full `.env.example`

See `clippingtool-worker/.env.example` for a copy-pasteable template.
