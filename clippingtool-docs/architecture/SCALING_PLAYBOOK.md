# ClippingTool — Scaling Playbook

> **Core rule**: Each subsystem scales according to its own bottleneck metric,
> independently of all others. Adding MediaMTX nodes does not require adding
> FFmpeg workers. Adding FFmpeg workers does not affect live channels.
>
> 📖 **Full Implementation Plan**: See [PHASE2-AUTOSCALING-SPEC.md](PHASE2-AUTOSCALING-SPEC.md) for the queue-driven Cloud API VM autoscaler and 1:1 stream provisioning architecture.

---

## The four independent scaling axes

```
YOUR SAAS
│
├── AXIS 1: Live stream traffic
│   Metric:  active_streams / node approaching 70% of capacity
│   Action:  Add MediaMTX node → register → placement picks it up
│   Cost:    Server only (MediaMTX is MIT licensed, $0 software cost)
│
├── AXIS 2: Clip processing jobs
│   Metric:  Queue depth + oldest_job_age_secs per pool
│   Action:  Add worker binary with correct WORKER_POOL_TYPE
│   Cost:    Server only (workers are stateless)
│
├── AXIS 3: API request traffic
│   Metric:  CPU > 70%, p99 latency > 200ms
│   Action:  Deploy another Rust API instance (fully stateless)
│   Cost:    Small VPS only
│
└── AXIS 4: Storage
    Metric:  R2 bucket size, NVMe disk_used_bytes per node
    Action:  R2 scales automatically; add NVMe node if DVR is local
    Cost:    Per-GB R2 pricing
```

---

## When to scale each component

### MediaMTX node

Scale when any of these is true on your most loaded node:
- `active_streams / capacity_streams > 0.70`
- `network_in_bps > 800 Mbps` (approaching 1 Gbps NIC saturation)
- `cpu_percent > 70%` (sustained, not burst)
- `disk_used_bytes` approaching the DVR retention limit
- `actual_state = 'degraded'` on multiple streams

**How to scale:** Deploy a new server with `servers/media-node/docker-compose.yml`.
The agent registers itself. The placement scheduler picks it up immediately.
Existing streams are not touched.

---

### FFmpeg workers (per pool)

#### Copy pool (`WORKER_POOL_TYPE=copy`)

Scale when:
- `ct:queue:clip-copy-high` depth > 50 AND oldest_job > 5s
- `ct:queue:clip-copy-normal` depth > 200 AND oldest_job > 30s
- Users are waiting more than 3s for a near-instant stream-copy clip

Copy jobs are very cheap (pure I/O, no decode/encode). One copy worker can run
20–50 concurrent jobs on a 1 Gbps server with NVMe.

#### CPU transcode pool (`WORKER_POOL_TYPE=cpu`)

Scale when:
- `ct:queue:clip-transcode` depth > (active_cpu_workers × max_concurrency × 1.5)
- oldest_job_age > 60s
- CPU workers are consistently at 100% utilization

A 32-core server can run ~6–8 concurrent 1080p H.264 transcodes. These are CPU-bound
and don't benefit from more concurrent jobs beyond core count.

#### Thumbnail pool (`WORKER_POOL_TYPE=thumbnail`)

Scale when:
- `ct:queue:thumbnail` depth > 100 AND oldest_job > 10s

Thumbnails are fast (< 1s per frame extract). Rarely a bottleneck.

---

### Rust API

Scale when:
- CPU > 70% sustained
- p99 request latency > 200ms
- WebSocket connections approach OS file descriptor limits

API is stateless — deploy another instance behind the load balancer. No
session state to migrate. PostgreSQL RLS context is set per-request.

---

## Capacity notes per component

### MediaMTX capacity — NOT a simple stream count

**Wrong mental model**: "This server handles 20 streams."

**Correct mental model**: This server handles 20 × (your specific workload).

| Variable            | 1080p30 6 Mbps                | 720p30 2 Mbps              | 4K60 25 Mbps             |
|---------------------|-------------------------------|----------------------------|--------------------------|
| Network ingest      | 6 Mbps × N streams            | 2 Mbps × N streams         | 25 Mbps × N streams      |
| Restream ×2 (YT+FB) | 12 Mbps × N outbound          | 4 Mbps × N                 | 50 Mbps × N              |
| DVR NVMe write      | ~2.7 GB/hr per stream         | ~0.9 GB/hr per stream      | ~11 GB/hr per stream     |
| CPU (routing only)  | Very low                      | Very low                   | Low (MediaMTX routes)    |

**Benchmark your specific workload** before setting `capacity_streams`.
Document results in `media_nodes.benchmark_streams` and `benchmark_bitrate_kbps`.

### FFmpeg transcode capacity — NOT proportional to stream count

| Workload              | CPU per job | Jobs/server (32 cores) |
|-----------------------|-------------|------------------------|
| 1080p copy (no encode)| < 5%        | 30–50 concurrent       |
| 1080p H.264 encode    | ~100% × 1   | 6–8 concurrent         |
| 720p H.264 encode     | ~50% × 1    | 12–16 concurrent       |
| Thumbnail extract     | < 2%        | 50+ concurrent         |

**Key insight**: You may have 100 live streams on MediaMTX and only need 1 copy
worker. Or you may have 5 live streams and need 10 transcode workers because
users are doing heavy crop/resize/overlay processing.

---

## Example: Major event scenario

```
T-1 hour (baseline):
  Live streams:    50
  MediaMTX nodes:  3  (MTX-01..03, ~17 streams each, 60% capacity)
  Copy workers:    1  (queue depth: 20, all finishing < 2s)
  CPU workers:     1  (queue depth: 5, finishing < 30s)

T=0 (event starts):
  Live streams:    55  (small increase)
  Clip requests:   2,000 in first 10 minutes
  Copy queue:      spiking to 500+
  CPU queue:       spiking to 200+

T+5min (autoscaler fires):
  MediaMTX nodes:  3 → 4  (one new stream pushed it over 70%)
  Copy workers:    1 → 12  (queue depth signal)
  CPU workers:     1 → 6   (queue depth + oldest_job > 60s)

T+2hr (event ends):
  Copy queue:      drained → scale copy workers back to 2
  CPU queue:       drained → scale cpu workers back to 1
  MediaMTX nodes:  stay at 4 (new streams remain active)
```

MediaMTX and FFmpeg scales are **completely uncoupled**. The event caused a 12×
increase in copy worker demand but only a 33% increase in media node count.

---

## Adding a new media node (runbook)

1. Provision server via Vultr Cloud API or manually (Vultr High Performance AMD)
2. Copy `servers/media-node/docker-compose.yml` and `.env.example`
3. Set `NODE_NAME` (unique), `NODE_REGION`, `CONTROL_PLANE_URL`, `NODE_API_TOKEN`
4. Set `CAPACITY_STREAMS` based on your benchmarks (default: 20)
5. `docker compose up -d`
6. Agent registers itself at `POST /v1/media-nodes/register`
7. Next new stream is placed on the new node by the scheduler
8. **No changes to existing streams or other nodes required**

---

## Adding a new FFmpeg worker (runbook)

1. Provision server (or use an existing one)
2. Copy `servers/worker/docker-compose.yml` and `.env.example`
3. Set `WORKER_POOL_TYPE` to the pool that needs more capacity
4. Set `REDIS_URL`, `CONTROL_PLANE_URL`, `WORKER_API_TOKEN`
5. `docker compose up -d`
6. Worker registers at startup and begins consuming jobs immediately
7. **No changes to the API, database, or other workers required**
