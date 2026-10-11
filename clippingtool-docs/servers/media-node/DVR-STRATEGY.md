# Media Node — DVR Strategy

How the **hybrid 48-hour DVR** works: newest 12h on local NVMe, full 48h window in R2, and how to scale the policy as channels grow.

> **Default values:** `dvr_window_hours = 48` (total window, per-tenant setting), `local_window_hours = 12` (fixed hot tier). All numbers in this document use 6 Mbps unless noted. Replace with load-test results when available.

---

## Hybrid DVR model

```
Live feed → MediaMTX (node)
                │
                │ segment-complete hook (each segment)
                ▼
        Local NVMe (newest 12h)          ← fast read path for clip workers
                │
                │ ship every completed segment to R2 immediately
                ▼
        R2 DVR bucket (full dvr_window_hours = 48h by default)
                │
                │ sweeper deletes objects older than dvr_window_hours
                ▼
             expired (deleted from both local and R2)
```

**Two-part rule:**
1. Every completed segment is shipped to R2 immediately — regardless of age. R2 is the single durable copy.
2. Local NVMe copy is deleted only when it is older than 12h **AND** `uploaded_at` is confirmed in `recording_segments` (EDGE-09). Never delete without upload confirmation.

---

## The three-tier content model

```
┌────────────────────────────────────────────────────────────────┐
│  Tier 1: LIVE                                                  │
│  ─────────────                                                 │
│  Source: MediaMTX in-memory buffer                             │
│  Access: immediate (sub-second)                                │
│  Retention: while stream is active only                        │
│  Used for: live preview; clip of newest seconds waits for      │
│            segment completion (EDGE-13)                        │
└────────────────────────────────────────────────────────────────┘

┌────────────────────────────────────────────────────────────────┐
│  Tier 2: HOT DVR (NVMe — newest 12h)                           │
│  ────────────────────────────────────                          │
│  Source: segments on local NVMe (also present in R2)           │
│  Access: fast (seconds to resolve + start FFmpeg)              │
│  Retention: 12h from segment end_time (fixed)                  │
│  Used for: "clip that moment from the last 12 hours"           │
│  Cost: included in server hardware                             │
└────────────────────────────────────────────────────────────────┘

┌────────────────────────────────────────────────────────────────┐
│  Tier 3: WARM DVR (R2 only — 12h to dvr_window_hours)          │
│  ──────────────────────────────────────────────────────        │
│  Source: R2 DVR bucket only (local copy deleted after 12h)     │
│  Access: a few seconds extra vs local (estimate; verify)       │
│  Retention: dvr_window_hours (default 48h, per-tenant)         │
│  Used for: "clip something from yesterday"                     │
│  Cost: ~$0.015/GB/month + $4.50/M writes                       │
└────────────────────────────────────────────────────────────────┘
```

**Design rule:** The NVMe is sized for 12h of the channel's bitrate, not the full DVR window. R2 provides the durability layer. This means a node failure loses at most one segment-plus-upload-lag of footage; everything earlier is safe in R2.

---

## Storage math

### Formula

```
local_disk_GB  = bitrate_Mbps × 0.45 × local_window_hours       (local NVMe, per channel)
r2_rolling_GB  = bitrate_Mbps × 0.45 × dvr_window_hours         (R2 DVR bucket, per channel)

Where: bitrate_Mbps × 0.45 ≈ GB/hour  (1 Mbps continuous ≈ 0.45 GB/h)
```

### Local NVMe footprint (12h hot tier, per channel)

| Bitrate | Local 12h disk | 180 GB NVMe headroom (after ~15 GB OS) |
|---|---|---|
| 4 Mbps | ~22 GB | ✅ room for a second 4 Mbps channel |
| 6 Mbps | ~32 GB | ✅ 133 GB free |
| 10 Mbps | ~54 GB | ✅ fits; no room for a second 10 Mbps channel |

**Pilot config (2 channels on 1 node):** two 6 Mbps channels use ~64 GB of the 160 GB NVMe for the local 12h buffer, leaving ~96 GB for OS, logs, and safety margin (40% disk utilization).

### R2 DVR bucket size (rolling steady state, per channel)

| Bitrate | 24h window | **48h default** | 7-day | 30-day |
|---|---|---|---|---|
| 4 Mbps | ~43 GB | ~86 GB | ~302 GB | ~1,296 GB |
| 6 Mbps | ~65 GB | **~130 GB** | ~454 GB | ~1,944 GB |
| 10 Mbps | ~108 GB | ~216 GB | ~756 GB | ~3,240 GB |

These are rolling steady-state sizes (new segments arrive; old ones are deleted by the sweeper).

**Important:** 24/7 channels never stop. Numbers above assume continuous ingest.

---

## How it works mechanically

### 1. MediaMTX records segments **[VERIFY format, naming, segment duration against deployed version]**

MediaMTX writes segments to the NVMe on each segment-complete event:

```
/mnt/nvme/recordings/
  live/<stream-path>/
    2025-01-15T10-00-00.ts   ← segment 0
    2025-01-15T10-00-04.ts   ← segment 1  (example: 4s segments)
    ...
```

Configuration in `mediamtx.yml`:
```yaml
recordSegmentDuration: 4s     # default; adjust after load test (DVR-07)
recordDeleteAfter: 0s         # Never auto-delete — sweeper manages this
```

Segment length drives upload operations cost and "clip last N seconds" wait. See `LOAD_TEST_PLAN.md` section 3.

### 2. Orchestrator ships each segment to R2 on segment-complete hook

On every `recording-segment-complete` hook from MediaMTX:
1. Upload `.ts` to R2 DVR bucket: `org/<org-id>/recordings/<stream-id>/<timestamp>.ts`
2. Record in `recording_segments`:

```sql
recording_segments
  id              UUID
  tenant_id       UUID          -- always present; used for tenant scoping
  stream_id       UUID
  node_id         UUID
  local_path      TEXT NULL     -- /mnt/nvme/...; NULL after local deletion
  object_key      TEXT          -- R2 DVR bucket key
  start_time      TIMESTAMPTZ
  end_time        TIMESTAMPTZ
  size            BIGINT
  uploaded_at     TIMESTAMPTZ NULL   -- NULL until R2 upload confirmed
```

3. Set `uploaded_at` only after verifying etag/size match.

### 3. Sweeper removes local copy after 12h (only if upload confirmed)

A background sweeper runs on the control plane:
1. Finds segments where `local_path IS NOT NULL AND uploaded_at IS NOT NULL AND end_time < NOW() - INTERVAL '12 hours'`
2. Deletes the local `.ts` file
3. Sets `local_path = NULL`

**Critical:** never delete local copy if `uploaded_at IS NULL`. See EDGE-09.

### 4. Clip request resolves segments (local-first, R2 fallback)

When a clipper requests `10:15:30 → 10:18:45`:

```
Rust API
  ↓
SELECT segments WHERE stream_id=$1
  AND start_time <= '10:15:30'
  AND end_time   >= '10:18:45'
  AND uploaded_at IS NOT NULL        -- only segments safely in R2
  ORDER BY start_time
  ↓
For each segment:
  if local_path IS NOT NULL → read from node's internal endpoint (fast)
  else                      → fetch from R2 DVR bucket (a few seconds extra)
  ↓
Dispatch clip job to FFmpeg worker
```

The `recording_segments` table is the single source of truth. Workers never scan the filesystem.

### 5. Sweeper enforces dvr_window_hours (retention)

The sweeper also handles expiry:
1. Finds segments where `end_time < NOW() - INTERVAL '{{dvr_window_hours}} hours'`
2. Deletes R2 object, deletes DB row
3. R2 lifecycle rule on the DVR bucket (set to `dvr_window_hours + 24h` as safety net) catches any stragglers — R2 lifecycle deletion is not exact

**Important:** the clips bucket (`clippingtool-media`) has no lifecycle rule. Clips are permanent.

---

## Clip read latency by footage age

| Footage age | Source | Extra time vs local |
|---|---|---|
| 0 – 12h | Node local disk via authenticated internal endpoint | None |
| 12h – dvr_window_hours (default 48h) | R2 DVR bucket | A few seconds for a typical clip (estimate; verify in load test) |
| Older than dvr_window_hours | Rejected — CLIP-08 error | — |

The newest seconds of a still-active segment are not yet available. The clip waits for segment completion or reads from the node directly **[VERIFY mechanism]**. UI states the minimum wait (CLIP-02).

---

## DVR window configuration (`dvr_window_hours`)

This is a **per-tenant setting** stored in the `tenants` table (DVR-11). The clip API, sweeper, and R2 lifecycle safety-net margin all read it from the database — no code change required to change the window.

### Plan tiers (example; set actual values at billing setup)

| Product tier | `dvr_window_hours` | Local NVMe footprint @ 6 Mbps | R2 rolling storage @ 6 Mbps |
|---|---|---|---|
| Standard | 48h (default) | ~32 GB | ~130 GB |
| Pro | 168h (7 days) | ~32 GB (local always 12h) | ~454 GB |
| Enterprise | Custom (up to 720h) | ~32 GB | up to ~1,944 GB/30d |

The local NVMe footprint is always 12h regardless of the DVR window, because the hot tier is fixed. Only R2 cost grows with a longer window.

### Window changes (EDGE-15)

- **Shortening** the window: sweeper immediately deletes footage outside the new window. Irreversible. UI must warn before confirming.
- **Lengthening** the window: does not recover deleted footage. Applies to new segments going forward.

---

## Adding a second media node

Add a second node when any of the following is sustained:

| Signal | Threshold |
|---|---|
| NVMe disk usage | > 70% of capacity |
| Active streams | Approaching `capacity_score` limit |
| CPU usage | > 70% |
| Monthly bandwidth | > 70% of 6 TB allowance |

Adding a node is purely additive — existing streams are never migrated. See [`OPERATIONS.md`](OPERATIONS.md) and [`../../runbooks/RUNBOOK-add-media-node.md`](../../runbooks/RUNBOOK-add-media-node.md).

---

## Open questions (resolve before implementation)

| # | Question | Blocks |
|---|---|---|
| 1 | Exact MediaMTX version and its recording format, naming template, segment-complete hook payload | DVR-01, DVR-07 |
| 2 | Local read-path design: authenticated internal node endpoint vs shipping-only | DVR-09 |
| 3 | Segment length (upload cost vs clip-wait): decide from load test | DVR-07, CLIP-02 |
| 4 | Does Vultr count inbound traffic toward the 6 TB allowance? | Bandwidth sizing |

See `LOAD_TEST_PLAN.md` sections 3 and 8a for the tests that resolve these.
