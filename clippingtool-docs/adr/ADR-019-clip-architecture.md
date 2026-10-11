# ADR-019: Clip Architecture — Five Modes, Copy-First, Wall-Clock Segment Resolution

**Status:** Accepted  
**Date:** 2024-01  
**Deciders:** Engineering  
**Relates to:** ADR-004 (FFmpeg processing), ADR-015 (segment ingestion), ADR-018 (phased build)

---

## Context

The core product value is **near-instant clipping from live streams**. An editor watching a broadcast should be able to clip the last 30 seconds, mark an in/out point live, or define an arbitrary time range — and receive a processed clip in seconds, not minutes.

The initial `clips/handlers.rs` used abstract millisecond offsets (`start_offset_ms`, `end_offset_ms`) without connecting them to the actual `recording_segments` DVR index. This meant:

1. The handler enqueued a job without resolving which files to process
2. The FFmpeg worker had no segment paths — it could not actually run
3. "Clip last 30 seconds" had no implementation path
4. Live mark in/out had no table or handler

This ADR defines the complete clip architecture: five clip modes, the segment resolution algorithm, the copy-vs-transcode decision, gap handling policy, and the FFmpeg concat format rules for mixed NVMe/R2 segment sources.

---

## Decision

### Five clip modes

| Mode | Name | Endpoint | Trigger |
|------|------|----------|---------|
| 1 | **RANGE** | `POST /v1/clips` | Explicit wall-clock `start_time` + `end_time` UTC |
| 2 | **LAST_N** | `POST /v1/clips/last-n` | "Clip last N seconds" button — API computes range |
| 3 | **MARK_START** | `POST /v1/clips/markers` | "Mark in" button during live stream |
| 4 | **MARK_STOP** | `POST /v1/clips/markers/:id/stop` | "Mark out" button — resolves Modes 3→1 |
| 5 | **EXPORT** | `POST /v1/clips/:id/export` | Re-encode existing clip with transforms |

All modes 1–4 ultimately resolve to a `(start_time, end_time)` wall-clock pair and a `Vec<segment_paths>` before enqueuing. Mode 5 operates on an already-clipped file.

---

### Wall-clock times replace millisecond offsets

**Old model:** `start_offset_ms`, `end_offset_ms` — abstract offsets with no defined epoch.

**New model:** `start_time: TIMESTAMPTZ`, `end_time: TIMESTAMPTZ` — wall-clock UTC.

Why:
- The `recording_segments` table uses `start_time`/`end_time` as wall-clock UTC
- Segment resolution is a time-range overlap query — offset integers cannot be used
- "Clip last 30 seconds from now" requires `now()` arithmetic, impossible with offsets
- Wall-clock times are human-readable in audit logs and the UI timeline

`start_offset_ms`/`end_offset_ms` are **kept for backward compatibility** only. For all stream-sourced clips, the canonical columns are `start_time`/`end_time`. New rows store both (offsets = `start_time.timestamp_millis()`).

---

### Segment resolution algorithm (`clips/service.rs`)

Given `(stream_id, organization_id, start_time, end_time)`:

```
1. SELECT segments WHERE stream_id = $1
                     AND organization_id = $2
                     AND end_time   > (start_time - 30s)  ← 30s pre-buffer
                     AND start_time < end_time
                     AND status IN ('available', 'archived')
   ORDER BY start_time ASC

2. IF segments IS EMPTY → 422 Unprocessable Entity
   "No recording segments found. Stream may not have been recording,
    or the time range is outside the DVR window."

3. Walk segments in order.
   IF gap between adjacent segments > 2000ms → 422 Unprocessable Entity
   "Recording gap of Xs at HH:MM:SS. Try a narrower range."

4. Compute trim offsets:
   start_trim_secs = max(0, start_time - first_segment.start_time)  [seconds into first segment]
   end_trim_secs   = min(last.duration, end_time - last.start_time) [seconds into last segment]
   duration_secs   = end_time - start_time                          [total requested duration]

5. Return ResolutionResult { segments, start_trim_secs, end_trim_secs, duration_secs, has_archived }
```

The 30-second pre-buffer ensures segments that start slightly before the clip range are included, allowing accurate input-seeking within the first segment.

**Gaps MUST NOT produce silent corrupt output.** A corrupted MP4 with missing frames is worse than a clear error. The 2-second gap tolerance handles normal segment boundary rounding without false positives.

---

### Copy-first, transcode only when needed

```
Default path (Modes 1–4):
  segments → ffconcat → ffmpeg -c copy → MP4 → R2
  Cost: ~0.01 CPU-seconds per hour of content

Transcode path (Mode 5 / needs_transcode=true):
  segments/clip → decode → filter graph → encode → MP4 → R2
  Cost: ~1 CPU-second per second of 1080p content
```

**The copy path is 10–50× cheaper.** It is the default for all raw clip creation. The transcode path is only triggered when the user explicitly requests:

- Crop / aspect ratio change (9:16, 1:1, etc.)
- Logo/watermark overlay
- Text captions
- Resolution change (e.g. 1080p → 720p)
- Different codec (re-encode for platform compatibility)

This distinction is **critical for unit economics at scale**. A platform with 1,000 daily clips would consume ~10 CPU-hours/day at copy rate vs. 1,000 CPU-hours/day at transcode rate.

---

### Queue routing

| Job type | Queue | Pool | Concurrency target |
|----------|-------|------|--------------------|
| `clip_copy` (high priority) | `ct:queue:clip-copy-high` | `copy` | 20–50 concurrent |
| `clip_copy` (normal) | `ct:queue:clip-copy-normal` | `copy` | 20–50 concurrent |
| `clip_transcode` | `ct:queue:clip-transcode` | `cpu` | 4–8 concurrent |
| `thumbnail` | `ct:queue:thumbnail` | `thumbnail` | 8 concurrent |

High-priority copy jobs (e.g. live event highlights from Mode 4 with `high_priority=true`) go to the separate high queue, which workers drain first.

---

### Archived segments (R2 presigned URLs)

Segments older than the NVMe rolling window are archived to R2. Their `recording_segments.status` changes from `'available'` to `'archived'` and `storage_path` becomes an R2 object key.

Before enqueuing, the API **must** generate presigned GET URLs for archived segments (15-minute TTL). The segment resolver returns the R2 object key; the handler generates the presigned URL and substitutes it into `segment_paths`.

> **Note (migration 012 era):** The current implementation passes the `storage_path` directly. Presigned URL generation for archived segments is the next implementation step before production use of archived segments.

The FFmpeg worker detects URL vs. path by the `http` prefix and formats the `ffconcat` list accordingly:

```
# Local NVMe path — single-quoted
file '/mnt/nvme/recordings/stream-abc/11-15-00.ts'

# R2 presigned URL — bare (no quotes in ffconcat for URLs)
file https://bucket.r2.cloudflarestorage.com/org/recordings/seg.ts?X-Amz-Signature=...
```

For URL-based concat lists, the worker adds `-reconnect 1 -reconnect_streamed 1 -reconnect_delay_max 5` before the `-f concat` input to handle transient R2 errors.

---

### Live clip markers (`live_clip_markers` table)

Modes 3 and 4 use the `live_clip_markers` table:

```sql
live_clip_markers (
    id              UUID  PRIMARY KEY,
    organization_id UUID  NOT NULL,
    stream_id       UUID  NOT NULL,
    created_by      UUID  NOT NULL,
    marked_at       TIMESTAMPTZ NOT NULL,   -- Mode 3: in-point
    stopped_at      TIMESTAMPTZ,            -- Mode 4: out-point (null if open)
    clip_id         UUID,                    -- FK to clips (set when create_clip=true)
    label           TEXT,                    -- optional editor label
    status          TEXT                     -- open | stopped | cancelled | expired
)
```

Lifecycle:
```
Mode 3 → INSERT status='open', marked_at=now()
Mode 4 → UPDATE status='stopped', stopped_at=now()
       → IF create_clip=true: resolve_segments(marked_at → stopped_at) → INSERT clip
       → UPDATE clip_id = new_clip.id

Auto-expire: markers open > 24h → status='expired'
```

The status constraint enforces explicit lifecycle — no marker can silently go stale.

---

### Optimistic locking on clips

`clips.version` is incremented on every update. The `PATCH /v1/clips/:id` handler requires the caller to provide the current `version`. If it doesn't match the DB value, the update is rejected with `409 Conflict`.

```
Editor A loads version 5
Editor B loads version 5

Editor A saves → DB version becomes 6

Editor B tries to save version 5
  → 409 Conflict: "clip was modified by another editor"
  → Editor B must reload before saving
```

This prevents silent last-write-wins overwrites in collaborative editing.

---

### Error responses

| Condition | HTTP | Error code |
|-----------|------|------------|
| No segments in range | 422 | `VALIDATION_ERROR` |
| Gap detected in segments | 422 | `VALIDATION_ERROR` |
| end_time ≤ start_time | 422 | `VALIDATION_ERROR` |
| end_time in the future | 422 | `VALIDATION_ERROR` |
| Duration > 2 hours | 422 | `VALIDATION_ERROR` |
| Marker not found | 404 | `NOT_FOUND` |
| Marker already stopped | 409 | `CONFLICT` |
| Asset not found | 404 | `NOT_FOUND` |
| Caller not Editor+ | 403 | `FORBIDDEN` |

422 responses include a human-readable `message` field describing the specific problem (e.g. "Recording gap of 8.2s at 11:17:45 UTC. Try a narrower range.").

---

### Mode 2: "last N seconds" live edge buffer

```
end   = now() - 1s
start = end - duration_secs
```

The 1-second buffer ensures the segment for the most recent second has been finalized by the MediaMTX node's recording agent before the API queries for it. Without this buffer, the current segment may still be open (status='writing') and would not appear in the resolution query.

---

## Consequences

### Positive

- **Clips are actually executable**: handlers now resolve real file paths before enqueuing
- **Near-instant "last N seconds"**: single API call, sub-second to enqueue
- **Live mark in/out**: first-class feature, not an afterthought
- **Gap detection**: users get actionable errors, never silent corrupt clips
- **Cost-optimal**: 90%+ of clips use the copy path (10–50× cheaper than transcode)
- **Mixed NVMe/R2**: clips from any DVR window, regardless of storage tier
- **Concurrent editors**: optimistic locking prevents silent overwrites

### Negative / tradeoffs

- **Presigned URL generation not yet wired** for archived segments (next step)
- **Wall-clock requirement**: clips from asset uploads still use offset semantics; both are supported but callers must use the new `start_time`/`end_time` fields for stream clips
- **2-second gap tolerance** may accept slightly overlapping segments at boundaries — this is intentional and tested safe for `-c copy` operation
- **Migration 012 required**: existing `clips` rows have `start_time = NULL` after migration until backfilled (backfill script in migration handles this automatically)

---

## Alternatives considered

### Single "offset from recording start" model
Rejected. No standard epoch for "recording start" across multiple segments/restarts. Wall-clock UTC is the only unambiguous reference point.

### Lazy segment resolution in the worker
Rejected. The worker would need a database connection, defeating the purpose of the job queue. Segment resolution belongs in the control plane (API), which has the DB connection and can return an informative error to the user before enqueuing.

### Pre-computing segment lists on segment ingest
Rejected. Clips are created from arbitrary time ranges defined at clip-creation time. Pre-computing all possible ranges is not feasible.

### Storing segment paths in Redis with the job
Accepted (current approach). Segment paths are embedded in the Redis job payload. This is self-contained and requires no additional lookup in the worker.
