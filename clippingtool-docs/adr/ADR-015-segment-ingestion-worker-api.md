# ADR-015: Recording Segment Ingestion + Worker Registration APIs

**Date:** 2025-01-15  
**Status:** Accepted  
**Deciders:** Platform team

---

## Context

Two critical paths were missing from the MVP:

1. **Recording segment tracking** — MediaMTX nodes write `.ts` segment files to local NVMe, but the control plane had no way to know they exist. The clipping engine cannot locate DVR segments without a database of `recording_segments` rows.

2. **Worker registration** — FFmpeg workers enqueue and process jobs, but the control plane had no record of which workers were online, their pool type, or their current load. Autoscaling signals (queue depth vs active worker capacity) were uncomputable.

---

## Decision

### Recording segment ingestion (agent-side)

The media node **agent** now:
1. Scans `$RECORDING_PATH/<stream_id>/*.ts` on every heartbeat interval.
2. Detects "complete" segments (file not modified in last 5 seconds).
3. POSTs to `POST /v1/recordings/segments` with `stream_id`, `media_node_id`, timestamps, path, and size.
4. Tracks reported segments in a local append-only file (`.reported_segments`) so they are not re-reported across restarts.

When the `sync-to-r2.sh` script uploads a segment to R2, it calls `POST /v1/recordings/segments/:id/archived` to update the `storage_path` to the R2 key and mark status `archived`.

### Worker registration (worker-side)

The FFmpeg worker:
1. Calls `POST /v1/workers/register` at startup with `worker_id`, `worker_pool`, `region`, `max_concurrency`.
2. Calls `POST /v1/workers/:worker_id/heartbeat` every 15 seconds with `state` and `active_jobs`.
3. On SIGTERM, sets state = `draining`, drains in-flight jobs (60s window), then state = `offline`.

The control plane exposes:
- `GET /v1/workers` — all workers + load
- `GET /v1/workers/pool/:pool_type` — pool-level aggregate stats
- `GET /v1/metrics/queues` — queue depth snapshots (written every 60s by background task)
- `GET /v1/metrics/nodes` — media node load summary  
- `GET /v1/metrics/workers` — worker pool utilization

---

## Consequences

### Positive

- The clipping engine can now resolve `start_offset_ms` → segment files by querying `recording_segments WHERE stream_id = X AND start_time <= T AND end_time >= T`.
- Autoscalers can poll `GET /v1/metrics/queues` to decide when to provision additional FFmpeg workers without needing direct Redis access.
- The admin UI can show a real-time view of which workers are online and processing jobs.
- Worker drain is fully observable — operators can confirm `active_jobs = 0` before decommissioning a worker.

### Negative / Trade-offs

- The agent's segment scanner uses wall-clock time as a proxy for `start_time`/`end_time`. If the system clock drifts, segment timestamps will be inaccurate.
  - **Mitigation**: The MediaMTX `recordPath` can include `%s` (Unix seconds) in filenames — the agent can parse this for accurate timestamps in a future iteration.
- The `.reported_segments` tracking file grows unboundedly. A cleanup job should prune entries older than the DVR retention window.
  - **Mitigation**: The `cleanup-segments.sh` script can also prune this file.

---

## Alternatives Considered

### inotify / fswatch instead of polling

The agent could use `inotify` to watch the recording directory instead of polling. This would be more responsive but adds a Linux kernel dependency and complicates the cross-platform build.

**Decision**: Polling at the heartbeat interval (15s) is acceptable latency for segment ingestion. Clipping a 3-minute highlight does not require sub-15-second segment awareness.

### MediaMTX hook → control plane

MediaMTX supports `runOnSegmentComplete` hooks. We could configure it to call a local script that reports segments. This would be more immediate but requires a config change on every node.

**Decision**: Agent-side polling is simpler and does not couple the segment reporting to MediaMTX internals.
