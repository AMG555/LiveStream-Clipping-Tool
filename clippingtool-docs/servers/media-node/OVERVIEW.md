# Media Node — Overview

**Role:** Live media ingest, DVR recording (hybrid: 12h local + R2), segment shipping
**Software:** MediaMTX + ClippingTool Media Agent
**Storage:** Local enterprise NVMe (hot 12h buffer); R2 DVR bucket (full `dvr_window_hours`, default 48h)

---

## What the media plane does

The media plane handles **all live video**. It accepts SRT/RTMP(S) from broadcasters, records a rolling DVR buffer (hybrid: newest 12h on local NVMe, all segments also shipped to R2), and reports node health to the control plane.

### Responsibilities

| Function | What happens |
|---|---|
| SRT / RTMP(S) ingest | Accepts push from hardware encoders, playout systems (24/7 news channels) |
| Publish authentication | MediaMTX calls our auth endpoint to validate stream keys **[VERIFY auth mode]** |
| Live playback | Serves low-latency stream to authenticated clippers (WebRTC or LL-HLS **[VERIFY]**) |
| Rolling DVR | Writes short segments to local NVMe on each segment-complete event |
| Segment shipping | Ships every completed segment to R2 DVR bucket immediately |
| Segment reporting | Agent notifies control plane of new segments via `recording-segment-complete` hook |
| Node health | Agent reports CPU, memory, disk, network in/out, monthly bandwidth used, active streams, bitrate to control plane every 15 s |
| Node lifecycle | Responds to PROVISIONING → ACTIVE → DRAINING → MAINTENANCE → OFFLINE |
| Restreaming (Growth) | Optional: FFmpeg copy mode per destination, managed as separate processes |

### What it does NOT do

- ❌ Run application logic (Rust API)
- ❌ Run FFmpeg clip processing (clips go to processing plane workers)
- ❌ Store data in PostgreSQL
- ❌ Accept API keys or credentials from browsers
- ❌ Expose MediaMTX Control API to the internet (port 9997 is localhost-only)

---

## Architecture

```
Broadcaster (OBS / hardware encoder)
         │
         │ RTMP (port 1935)
         ▼
     MediaMTX
         │
         ├──────────────────────────→ YouTube (RTMP)
         ├──────────────────────────→ Facebook (RTMP)
         │                            Other destinations
         │
         ├──────────────────────────→ HLS (port 8888) → internal preview
         │
         └──────────────────────────→ Local NVMe
                                          │
                                     1-min .ts segments
                                          │
                                    Media Agent (sidecar)
                                          │
                                          │ HTTPS
                                          ▼
                                    Rust API (segment registration)
                                          │
                                    (async) NVMe → R2 archival
```

---

## Components on each node

### MediaMTX

- Open-source media server (https://github.com/bluenviron/mediamtx)
- Handles RTMP/RTSP/HLS/WebRTC
- HTTP API on port 9997 (internal only — never expose to internet)
- Configuration in `mediamtx.yml`

### ClippingTool Media Agent

- Built from `clippingtool-media-node/`
- Sidecar process running alongside MediaMTX
- Responsibilities:
  - Heartbeat: POST `/v1/media-nodes/:id/heartbeat` every 15 seconds
  - Segment scan: watch `/recordings/` for new `.ts` segments
  - Segment report: POST to Rust API when new segments are ready
  - Node deregistration: graceful DRAINING on shutdown

### Local NVMe

- Hot storage for the newest **12 hours** of each channel's DVR (fixed)
- Segments written by MediaMTX during ingest; also shipped to R2 DVR bucket immediately
- Read by FFmpeg workers for clip extraction (local-first; R2 fallback for older footage)
- Local copy deleted by the sweeper after 12h **only when** R2 upload is confirmed (EDGE-09)

---

## Node lifecycle states

```
PROVISIONING → ACTIVE → DRAINING → MAINTENANCE → ACTIVE
                              └───────────────→ OFFLINE
```

| State | New streams assigned? | Existing streams affected? |
|---|---|---|
| `PROVISIONING` | No | No streams yet |
| `ACTIVE` | ✅ Yes | Running normally |
| `DRAINING` | ❌ No | Still running until ended |
| `MAINTENANCE` | ❌ No | None (active_streams = 0) |
| `OFFLINE` | ❌ No | None |

**Key rule:** Setting a node to DRAINING never disrupts existing live channels.
New streams are placed on other ACTIVE nodes. Existing streams run until
the broadcaster ends them or the stream is manually stopped.

---

## Stream assignment

**MVP / Pilot:** 1 channel per node. A channel is assigned to a specific node at creation and stays there (`stream.media_node_id`). No blind load balancing of live streams.

**Growth (MEDIA-04):** scheduler scores nodes by capacity formula (disk, bandwidth, CPU, bitrate, DVR window) and can pack more than one channel per node when the load test confirms it is safe.

```
Create Stream
      ↓
Orchestrator / Scheduler
      ↓
SELECT healthy ACTIVE node (MVP: pre-assigned or lowest-load; Growth: capacity formula)
      ↓
Register stream on node via MediaMTX API
      ↓
Return SRT/RTMP(S) ingest URL + stream key to broadcaster
```

Once assigned, a stream **never moves** unless explicitly migrated (Growth: MEDIA-06 drain and migrate). Live streams are never autoscaled or auto-destroyed.

---

## DVR / rolling buffer (hybrid)

MediaMTX records each stream as short segments on local NVMe. **[VERIFY format, naming, segment duration against deployed version]**

```
/mnt/nvme/recordings/
  live/<stream-path>/
    2025-01-01T11-15-00.ts    ← segment 0
    2025-01-01T11-15-04.ts    ← segment 1  (example: 4 s segments)
    ...
```

Every completed segment is shipped to R2 DVR bucket immediately. Each segment is tracked in `recording_segments`:

| Column | Description |
|---|---|
| `tenant_id` | Always populated; used for tenant scoping and deletion |
| `stream_id` | Which channel this segment belongs to |
| `node_id` | Which node recorded it |
| `local_path` | NVMe path; `NULL` after local copy is deleted |
| `object_key` | R2 DVR bucket key (permanent until sweeper expires it) |
| `start_time` / `end_time` | Wall-clock range |
| `uploaded_at` | `NULL` until R2 upload is confirmed; local copy must not be deleted until this is set |

When a clipper requests `11:15:30 → 11:18:45`, the Rust API resolves the covering segments from this table — no filesystem scan. Read path: local NVMe if `local_path IS NOT NULL`, else R2.

For the full flow, see [`DVR-STRATEGY.md`](DVR-STRATEGY.md).

---

## Node pool concept

Don't think of MediaMTX as one server — think of it as a node pool:

```
MediaMTX Node Pool
├── MTX-01  (region: eu-west-1)
├── MTX-02  (region: eu-west-1)
├── MTX-03  (region: us-east-1)
└── MTX-04  (region: ap-south-1)
```

Nodes register themselves with the control plane at startup. The scheduler
knows each node's region, capacity, health, and active stream count.

Adding a node is additive — no migration, no restart of existing nodes.
