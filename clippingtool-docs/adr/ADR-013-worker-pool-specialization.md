# ADR-013: Worker Pool Specialization and Independent Scaling Axes

**Status:** Accepted  
**Date:** 2025  
**Deciders:** Engineering team

---

## Context

The previous architecture treated all FFmpeg workers as interchangeable. A single
binary consumed all queue types. This created several problems:

1. **Resource contention**: A stream-copy job (pure I/O, ~1% CPU) competes for
   concurrency slots against a full 1080p H.264 transcode (100% of one core for
   30–60 seconds). The semaphore treats them identically.

2. **Incorrect scaling signal**: "Number of live streams" is NOT the right signal
   for FFmpeg scaling. You can have 3 live streams and 500 pending transcode jobs,
   or 100 live streams and 0 pending jobs. The signals are independent.

3. **False economy**: Adding more MediaMTX nodes when the bottleneck is the
   transcode queue does nothing. Adding more transcode workers when you have 200
   live streams and a full copy queue does nothing.

---

## Decision

We separate FFmpeg workers into **pool types**, each consuming from dedicated queues:

| Pool type  | Queue(s)                                  | Scaling signal         | Typical concurrency |
|------------|-------------------------------------------|------------------------|---------------------|
| `copy`     | `clip-copy-high/normal/low`               | Copy queue depth       | 20–50               |
| `cpu`      | `clip-transcode`                          | Transcode queue depth  | 4–8 per 16 cores    |
| `thumbnail`| `thumbnail`                               | Thumbnail queue depth  | 8–16                |
| `subtitle` | `caption`, `transcription`                | Caption queue depth    | 4                   |
| `ai`       | `ai-analysis`                             | AI queue depth         | 2 (Phase 3)         |
| `export`   | `clip-transcode`, `clip-copy-low`         | Export queue depth     | 2–4                 |

Each worker process has `WORKER_POOL_TYPE` set at deployment time. The queue
consumer only subscribes to that pool's queues.

### The four independent scaling axes

```
                         CONCURRENT STREAMS
                               ↕
                         MediaMTX cluster
                         (scale when: active_streams approaches capacity × 0.70)

                         COPY QUEUE DEPTH
                               ↕
                    copy-pool FFmpeg workers
                    (scale when: queue_depth > N × concurrency × SLA_seconds)

                    TRANSCODE QUEUE DEPTH + CPU
                               ↕
                    cpu-pool FFmpeg workers
                    (scale when: queue_depth > X or oldest_job_age > Y)

                         API REQUEST RATE
                               ↕
                         Rust API instances
                         (scale when: CPU > 70% or p99 latency > 200ms)
```

### Queue depth snapshots for autoscaling

The `queue_depth_snapshots` table records point-in-time queue depth + oldest job
age every minute. The autoscaler in the control plane (Vultr Cloud API)
polls this table via `/v1/metrics/queues` to decide when to provision workers.

### Example: major event scenario

```
Before event:
  MediaMTX:  3 nodes (50 streams)
  copy pool: 1 worker
  cpu pool:  1 worker

During event (10,000 users, 2,000 clip requests):
  MediaMTX:  3 → 4 nodes  (streams grew slightly)
  copy pool: 1 → 15 workers  (queue depth spiked)
  cpu pool:  1 → 5 workers   (transcode demand spiked)

After event:
  copy pool: scale back down as queue empties
  cpu pool:  scale back down
```

MediaMTX and FFmpeg workers scale according to their **own** demand curves.

---

## Consequences

- **Positive**: Correct resource sizing. Copy jobs (I/O-bound, cheap) never block
  transcode jobs (CPU-bound, expensive) and vice versa.
- **Positive**: Autoscaling is now possible using a single metric per pool (queue
  depth + oldest job age) rather than a composite guess.
- **Positive**: GPU workers can be introduced as a fourth pool (`gpu`) without
  touching any existing code — just deploy with `WORKER_POOL_TYPE=gpu`.
- **Positive**: Workers are fully stateless. If a copy worker dies, its in-flight
  job re-queues. No data is local to a worker — all output goes to R2.
- **Negative**: Slightly more operational complexity (3 pool types to monitor
  instead of 1). Mitigated by the `/v1/metrics/queues` endpoint + Grafana dashboard.
- **Neutral**: On a small deployment, all pools can run on the same physical server
  as separate processes. On a large deployment they run on separate servers.
