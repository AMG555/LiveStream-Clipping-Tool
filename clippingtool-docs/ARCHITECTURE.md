# Architecture: Live Stream Clipping SaaS for 24/7 News Channels (MediaMTX)

> Companion to `USER_STORIES.md` (story IDs like `CLIP-03`), `SECURITY.md`, and `LOAD_TEST_PLAN.md`.
> Anything marked **[VERIFY]** depends on external product behaviour (MediaMTX, R2, Vultr, YouTube, Meta) that must be checked against current official docs for the deployed version before implementing. Do not assume.
> All capacity, cost, and timing numbers are **estimates until the load test** measures them.

## 1. Principles

1. **Product focus:** clipping from **24/7 news channels**. Channels never stop, so media capacity is provisioned ahead of need and is never autoscaled reactively. First pilot: 2 channels after the MVP.
2. **Three planes**, independently scalable:
   - **Control plane**: tenants, users, billing, channels, permissions, publishing, public API.
   - **Media plane**: ingest, DVR, recording (MediaMTX nodes).
   - **Processing plane**: clipping, FFmpeg, thumbnails, later captions/transcription.
3. **The SaaS owns state; MediaMTX executes state.** PostgreSQL holds desired state; MediaMTX reports actual state.
4. **Nothing outside the Media Orchestrator talks to MediaMTX.** MediaMTX code lives only in `providers/mediamtx/`. MediaMTX is the only media server; no multi-provider abstractions.
5. **Normalized state.** The frontend and API never expose raw MediaMTX responses.
6. **Tenant isolation at every layer**, tenant ID derived from auth, never from client input.
7. **Hybrid DVR:** 48h total window by default (`dvr_window_hours`, per tenant), newest 12h on the node's local disk, every completed segment also in a private R2 DVR bucket. **Clips are permanent** in a separate bucket.
8. **Simple first.** No Kubernetes — autoscaling via Vultr Cloud API instead. Design boundaries for Growth features, build only what the current stage needs.

## 2. System overview

```
                               INTERNET
                                  │
                  ┌───────────────┴────────────────┐
                  ▼                                ▼
           Cloudflare Edge                  Channel ingest
                  │                       SRT / RTMP(S) from playout
       ┌──────────┴──────────┐                       │
       ▼                     ▼                       ▼
  SvelteKit App        api.example.com        MediaMTX nodes
  (Pages/Workers)      (WAF → API GW)       (1 channel per node)
                             │                       │
                             ▼                       │  segment-complete hook
                       Rust API Cluster ◄─ WebSocket │  + heartbeats
                             │                       │
        ┌──────┬─────────┬───┴────┬─────────┐        │
        ▼      ▼         ▼        ▼         ▼        │
      Auth  Tenant   Streams   Billing  Publishing   │
                         │                  │        │
                         ▼                  │        │
                MEDIA ORCHESTRATOR ◄────────┼────────┘
                         │                  │
                         ▼                  ▼
                 Segment index          Publish queue ──► YouTube / Meta adapters
                 (Postgres)
                         │
       ┌─────────────────┼──────────────────┐
       ▼                                    ▼
  Node local disk (12h)              R2 DVR bucket (48h, private)
       │                                    │
       └───────────┬────────────────────────┘
                   ▼
              Clip Service → Queue → FFmpeg workers
                                          │
                                          ▼
                                   R2 clips bucket (permanent, private)
                                          │
                                          ▼
                          CDN / signed URLs / platform fetch
```

## 3. Media Orchestrator

A bounded context. The rest of the system speaks in **product terms**, not MediaMTX terms.

**Product-level operations:** `CreateStream`, `StartStream`, `StopStream`, `GetStreamStatus`, `StartRecording`, `GetRecording`, `DeleteRecording`, `CreateClip`, and (Growth) `CreateDestination`, `StartRestream`, `StopRestream`.

**Never in application code:** raw MediaMTX API calls or MediaMTX config keys.

```
media-orchestrator/
├── domain/
│   ├── stream.rs
│   ├── recording.rs            # recording + segment index types
│   ├── clip.rs
│   ├── destination.rs          # Growth
│   └── media_node.rs
├── application/
│   ├── create_stream.rs
│   ├── start_stream.rs
│   ├── stop_stream.rs
│   ├── create_clip.rs
│   ├── ship_segment.rs         # upload completed segment to R2
│   ├── expire_segments.rs      # sweeper
│   └── migrate_stream.rs       # Growth
├── providers/
│   └── mediamtx/
│       ├── client.rs           # Control API client
│       ├── mapper.rs
│       ├── hooks.rs            # inbound hook/event handling
│       ├── config.rs           # config generation (Growth)
│       └── health.rs
├── placement/
│   ├── scheduler.rs
│   ├── capacity.rs             # capacity formula (section 7)
│   └── region.rs
├── provisioning/               # Pilot/Growth: create nodes via Vultr API
│   └── vultr.rs
└── reconciliation/             # Growth
    ├── desired_state.rs
    └── reconciler.rs
```

**Interface shape.** One trait or plain struct with product-level methods is enough. It exists to keep MediaMTX out of the rest of the code, not to allow swapping providers. Final signatures are decided at implementation time from the stories and what MediaMTX supports **[VERIFY]**.

## 4. MediaMTX integration surface

All **[VERIFY]** against the deployed version's docs.

| Need | MediaMTX mechanism (to confirm) | Story |
|---|---|---|
| Ingest (SRT/RTMP/RTMPS) | Publish protocols on a path | STRM-01, SEC-01 |
| Stream key / publish auth | MediaMTX authentication (internal, HTTP callback, or JWT) calling our auth endpoint | STRM-01/02 |
| Detect feed up/down | Path ready / not-ready hooks or Control API path status | STRM-03/04, MEDIA-08 |
| DVR recording | Per-path recording to disk in segments (fMP4 or MPEG-TS), segment duration and path template | DVR-01 |
| Local retention (12h) | MediaMTX delete-after setting **and/or** our own cleanup after R2 upload is confirmed | DVR-08 |
| Know a segment is complete | Recording-segment-complete hook | MEDIA-08, DVR-07 |
| Live low-latency view | WebRTC or LL-HLS read. **Check audio:** RTMP/SRT feeds usually carry AAC audio, which WebRTC does not support without transcoding; LL-HLS handles AAC | CLIP-01 |
| Viewer/reader limits | Per-path reader limits or our own gateway | STRM-07 |
| Restream (optional) | Likely managed FFmpeg (copy mode) per destination; MediaMTX may not push RTMP out natively | DEST-* |
| Node stats | Control API + host metrics agent | MEDIA-01 |

**Rule:** if a mechanism is not confirmed by the docs, add it to section 21 instead of guessing.

## 5. Stream lifecycle

```
PROVISIONING → READY → STARTING → LIVE ─┬→ DEGRADED → RECOVERING → LIVE
                                        └→ STOPPING → STOPPED
                                 (any) → FAILED
```

- The state machine lives in our database. Transitions come from orchestrator actions and mapped MediaMTX events.
- Clients read `GET /streams/:id` and receive normalized state only.
- For 24/7 channels, `DEGRADED` also covers **signal-quality issues** (no signal, black, frozen, silent) once `NEWS-01` exists.

## 6. Desired vs actual state (Growth)

```
PostgreSQL (desired) → Reconciler → Orchestrator → MediaMTX API → Actual state
        ▲                                                            │
        └──────────────── drift detected ◄───────────────────────────┘
```

MVP: store desired-state columns from day one; automated reconciler comes later.

## 7. Media nodes, capacity, placement

### Node registry (`media_nodes`)
`id, region, zone, hostname, private_ip, public_ip, plan, capacity_score, cpu_percent, memory_percent, network_in, network_out, bandwidth_used_month, bandwidth_allowance, disk_used, disk_free, active_streams, status, last_heartbeat`

### Heartbeats (MEDIA-01, MEDIA-02)
Each node reports CPU, RAM, disk, network, monthly bandwidth used, active streams, recording count, bitrate, health. A stale heartbeat marks the node `UNHEALTHY` and stops new placements there.

### Capacity formula (basis for `capacity_score`)
```
disk_per_stream_GB      = bitrate_Mbps × 0.45 × local_window_hours          (Mbps × 0.45 = GB/hour)
bandwidth_per_stream_TB = outbound_copies × bitrate_Mbps × 0.324            (per 24/7 month; 6 Mbps ≈ 1.94 TB)

streams_per_node = min(
   floor(0.70 × disk_GB      / disk_per_stream_GB),
   floor(0.70 × bandwidth_TB / bandwidth_per_stream_TB)
)
```
`outbound_copies` counts every copy leaving the node: R2 shipping (1), each restream destination, and each full-quality viewer stream. The 0.70 factor leaves headroom. **Replace the estimates with load-test results.**

### Placement
- **MVP / Pilot:** one channel per node, assigned at creation, stored as `media_node_id`.
- **Growth (MEDIA-04):** scheduler scores nodes by the formula, health, region, tenant policy; packs more than one channel per node only when measurements allow.

### No blind load balancing
A live stream has state on one node. Route by `stream.media_node_id`, never round-robin. Moving a stream is an explicit migration.

## 8. Failure handling and redundancy

Node death (heartbeat timeout):
```
Failure detector → node UNHEALTHY → stop new placements
                → affected channels → DEGRADED/FAILED, alert
                → recovery (re-place channel on spare node, re-issue ingest details)
```

**Honest limit:** ingest sent only to a dead node is lost. With the hybrid DVR, everything up to the last uploaded segment survives in R2, so only the unshipped tail (about one segment plus upload lag) is at risk.

For a 24/7 news channel an outage is visible. The first upgrade after the pilot is **dual ingest (MEDIA-13):**
```
Playout ──► Primary node   (records + ships segments)
        └─► Backup node    (records + ships segments)
```
Both record. Clip lookup prefers the primary's segments and fills gaps from the backup. This also allows maintenance restarts without a gap. It doubles ingest and disk for that channel, and needs logic to reconcile the two recordings.

Watch for **split-brain** (EDGE-08): heartbeat lost but node still ingesting. Never start a duplicate ingest without fencing.

## 9. DVR and clipping pipeline

### Hybrid DVR (48h total by default, 12h local, 36h R2-only)
```
Live feed → MediaMTX node → local disk (newest 12h)
                                │  segment-complete hook
                                ▼
              upload to R2 DVR bucket (private, window = dvr_window_hours)
                                │
                                ▼
            update recording_segments (object_key, uploaded_at, local_path)
                                │
             local copy removed after 12h AND upload confirmed
```
- MediaMTX writes segments locally **[VERIFY format, naming, segment length]**.
- On each completed segment the orchestrator uploads it to the **DVR bucket** with a single PUT (small segments avoid multipart cost) and records it in `recording_segments`: `tenant_id, stream_id, node_id, local_path (nullable), object_key, start_time, end_time, size, uploaded_at`.
- A local copy is deleted only when it is older than 12h **and** `uploaded_at` is set (EDGE-09).
- The DVR bucket is **separate from the clips bucket** so a lifecycle rule can never delete real clips.

### Retention (default 48h) and deletion
R2 lifecycle deletion is not exact: objects are typically removed within about 24 hours after their expiry, so an object due to expire at 48h may live noticeably longer **[VERIFY current R2 docs]**. Therefore:
1. **The application enforces the window.** Clips older than `dvr_window_hours` (default 48h) are rejected (CLIP-08). The window is a per-tenant setting (DVR-11); shortening it deletes the extra footage and lengthening it does not restore what is gone.
2. **A sweeper** deletes expired segments using the `recording_segments` index, in batches, for exact retention.
3. **A lifecycle rule** on the DVR bucket (about 3 days for the 48h default, always longer than the longest tenant window) is only a safety net.
4. Deleting a recording removes DB rows, local files, and R2 objects (DVR-04).

### Clip creation
```
Clipper selects range
   → API creates clip_job
   → Validate permission + entitlement (server-side)
   → Look up covering segments in recording_segments (may span several: CLIP-07)
   → Enqueue job
   → FFmpeg worker fetches segments: node local first, R2 for older/missing
   → Cut/concat (stream copy where possible), thumbnail
   → Upload to R2 clips bucket
   → Clip READY → event → dashboard (and optional publish step)
```

**Read path (DVR-09):**

| Footage age | Source | Extra time |
|---|---|---|
| 0-12h | Node local disk via authenticated internal endpoint | None |
| 12h to window (default 48h) | R2 DVR bucket | A few seconds for a typical clip (estimate; a 60 s clip at 6 Mbps is about 45 MB) |
| Older than the window | Rejected | n/a |

Longer clips download more (a 15-minute clip at 6 Mbps is about 675 MB).

**Very recent moments (EDGE-13):** the newest seconds are in a segment not yet finished. The clip waits for that segment, or reads it from the node. The UI states the minimum wait (CLIP-02); shorter segments reduce it but increase R2 write operations.

**Stream-copy limits:** cuts without re-encoding snap to keyframes **[VERIFY]**; decide whether to re-encode the first GOP. Reframing to 9:16, watermarks, and burned-in captions require re-encoding (CPU-heavy).

### Idempotency (OPS-01, CLIP-09)
Each job has `job_id`; the output key is deterministic (`{tenant_id}/{stream_id}/clips/{clip_id}/master.mp4`). A crashed worker retries safely; double execution overwrites the same key.

## 10. Queues and workers

| Stage | Queues |
|---|---|
| MVP | `clip`, `thumbnail`, `events/webhooks`, `billing/usage` |
| Pilot | + `publish`, `reframe/transcode` |
| Growth | `clip-high/normal/low`, `caption`, `transcription`, `ai-analysis`, `notifications` |

One tenant's burst must not delay billing or webhooks. Every job carries `tenant_id`. Workers scale independently of the API and media nodes (section 17).

## 11. Publishing service (Pilot)

Posts finished clips to external platforms. Separate from optional **restream destinations**: destinations use stream keys; publishing uses **OAuth tokens** and platform upload APIs.

```
Clip READY ──► (optional approval PUB-05) ──► publish job ──► platform adapter ──► post URL / status
                                                  │
                                       OAuth tokens (encrypted) + format preset
```

- **Adapters per platform** (`publishing/youtube`, later `meta`) behind one small internal interface, same pattern as the orchestrator boundary.
- **Format presets** (PUB-04): aspect ratio, max duration, codec (e.g. H.264 + AAC MP4) per platform **[VERIFY each platform's current limits]**. Reframing runs in the processing plane.
- **Job model:** status (`queued, uploading, processing, posted, failed`), retries with backoff, idempotency key per clip+platform+account, stored post URL.
- **Credentials:** OAuth access/refresh tokens stored encrypted (envelope encryption), never returned to the frontend; disconnect revokes and deletes them (PUB-06).
- **Approval (PUB-05):** optional per tenant. Only users with `publish.approve` can release a clip to an external platform.

**Platform constraints to plan around (verified against docs at time of writing; re-check):**
- **YouTube:** uploads through the API from unverified/unaudited API projects (created after 28 July 2020) are restricted to private until the project passes a compliance audit. Uploads cost API quota, and Google is changing the quota model. Apply for the audit early.
- **Meta / Instagram:** the API fetches the video from a URL, so the file must be on a publicly accessible server at the time of the attempt. Apps serving accounts they do not own need App Review (and business verification). Use short-lived R2 signed URLs for the fetch.
- **Others (TikTok, X):** not researched yet; expect similar approval steps.

## 12. Control-plane services

```
api-gateway
   ├── auth            (AUTH-*)
   ├── tenant          (AUTH-*)
   ├── streams         (STRM-*, uses Orchestrator)
   ├── recordings      (DVR-*)
   ├── clips           (CLIP-*)
   ├── publishing      (PUB-*)
   ├── destinations    (DEST-*, optional)
   ├── billing         (BILL-*)
   ├── entitlements    (BILL-05)
   └── usage           (BILL-06)
```

Internal services are not exposed to the internet. Start as a modular monolith or few services; split when needed.

### Tenancy and RBAC
- Every request carries `tenant_id`, `user_id`, `roles`, `permissions`, derived from authenticated membership.
- Layers: app checks, PostgreSQL RLS where useful, tenant-scoped storage paths, `tenant_id` on every job and stream.
- Permissions: `stream.{read,create,delete,start,stop}`, `recording.{read,delete}`, `clip.{create,read,delete}`, `publish.{create,approve}`, `destination.{create,manage}`, `billing.{read,manage}`, `team.manage`, `api_keys.manage`.
- Organization → Workspace → Members → Roles. Custom roles are Enterprise.

## 13. Events and realtime

```
MediaMTX hook/API → Orchestrator (normalize) → Event Bus → Realtime Gateway → WebSocket → SvelteKit
                                                  ├→ Usage
                                                  ├→ Notifications
                                                  └→ Webhooks (Growth)
```

Core events: `stream.status.changed`, `recording.segment.completed`, `recording.segment.uploaded`, `clip.progress.changed`, `clip.ready`, `publish.status.changed`, `node.health.changed`, `signal.alert`.

Redis holds short-lived state (status cache, locks, rate limits, presence), never irreplaceable business data.

## 14. Data and billing

- **PostgreSQL:** one logical cluster with schemas `identity, tenants, streams, media, recordings, clips, publishing, billing, usage, audit, notifications`. Connection pool. Production: managed with backups and point-in-time recovery.
- **Billing flow:** SvelteKit → Billing API → payment provider → webhook → Billing Service → Postgres → Entitlement Service. Stream, clip, and publish operations ask the Entitlement Service. Never rely on frontend plan checks.
- **Usage events:** `stream_minute, recording_minute, segment_bytes_shipped, clip_created, clip_minute, publish_job, storage_added` (later `transcription_minute, ai_minute`). Per-channel cost tracking (BILL-07) combines node cost, bandwidth, R2 storage/operations, and processing.

## 15. Security summary

Full detail in `SECURITY.md`. Key points: encrypted ingest (SRT passphrase or RTMPS), publish auth through our API, private network for the MediaMTX Control API, envelope encryption for stored secrets and OAuth tokens, private buckets with signed URLs, sandboxed FFmpeg workers, cross-tenant tests, takedown workflow.

## 16. Observability and alerts

OpenTelemetry for traces, metrics, and logs, correlated by `tenant_id`, `stream_id`, `job_id`.

**Media metrics:** active streams, in/out bitrate, packet loss, recording failures, node CPU/RAM/disk/IOPS, **monthly bandwidth used**, **segment-upload lag**.

**News-specific signal checks (NEWS-01, Pilot):** no signal, black frame, frozen video, silent audio. Runs as a lightweight probe (for example an FFmpeg/analysis process reading the feed); check its CPU cost on the node or run it on a separate host.

**MVP alerts:** node offline, disk > 80% / > 90%, CPU > 90%, feed disconnected, recording failed, segment-upload lag or failures, clip queue over threshold, FFmpeg failure rate, R2 upload failure, bandwidth > 70% / > 90% of allowance. **Pilot:** signal-quality alerts, publish failures. **Growth:** Postgres replication lag, Redis unavailable.

## 17. Reference deployment and scaling model

### Pilot deployment (2 channels)

| Piece | Spec | Count | Est. cost/month |
|---|---|---|---|
| Media node | Standard plan: 4 vCPU / 8 GB / 180 GB / 6 TB | 1 per channel = 2 | 2 × $48 |
| FFmpeg worker | Same spec, shared by all channels | 1 | $48 |
| Control plane | Small always-on server: Rust API, Redis, orchestrator, realtime | 1 | ~$24 (estimate) |
| Database | Managed PostgreSQL | 1 | check current price |
| Object storage | R2 (DVR bucket + clips bucket) | n/a | see below |

Total about **$170-200/month** before Postgres and R2. Prices are from the provider plans quoted during design; re-check.

The control plane stays **off the media nodes** so one cannot take down the other.

### Sizing on the standard media node (24/7, one channel)

| Bitrate | Local 12h disk | Full 48h if local only | Outbound: R2 shipping alone | + 1 restream destination |
|---|---|---|---|---|
| 4 Mbps | ~22 GB | ~86 GB | ~1.3 TB/mo | ~2.6 TB/mo |
| 6 Mbps | ~32 GB | ~130 GB | ~1.9 TB/mo | ~3.9 TB/mo |
| 10 Mbps | ~54 GB | ~216 GB (exceeds the 180 GB disk) | ~3.2 TB/mo | ~6.5 TB/mo (exceeds 6 TB) |

Notes: disk figures exclude the OS/logs (roughly 10-15 GB). Inbound ingest is not counted here; **confirm whether the provider counts inbound traffic** and the overage rate. At 10 Mbps, shipping and restreaming cannot both run on one node. Full-quality viewers each add another copy, hence the viewer cap (STRM-07) and the low-bitrate monitor stream (NEWS-03).

### R2 cost estimate (per continuously live channel, 6 Mbps)
- Rolling storage at 6 Mbps: about 65 GB per 24h of window, roughly $1/month per 24h at $0.015/GB-month. The 48h default is about 130 GB, roughly $2/month; 7 days is about $7/month; 30 days about $29/month (10 Mbps is about 1.7x these).
- Uploads with 4-second segments: about 21,600 writes/day, roughly $3/month at $4.50 per million writes. 2-second segments double it; 10-second segments cut it by more than half.
- Reads for clipping: negligible. Egress: free.
- **[VERIFY]** current R2 pricing before budgeting.

### Media scaling: provision ahead, never reactively
- A 24/7 channel is never idle, so autoscaling and scale-to-zero do not apply to media nodes, and destroying a node deletes its local DVR.
- **New channel:** the orchestrator creates a standard node through the Vultr Cloud API (or a script), registers it, then places the stream (MEDIA-10).
- **Warm spare (Growth):** keep one spare node ready so a new channel does not wait for a server to boot; later it doubles as the dual-ingest backup.
- **Scale down:** only by explicit drain or manual action, never automatic.
- **Plan size** is a per-tenant policy value (default standard plan), so a 10 Mbps channel can get a bigger-disk node or a shorter local window (MEDIA-12).
- Packing 2 channels per node is possible only when the capacity formula and load test allow it (for example 4 Mbps with the 12h local window).

### Processing scaling: scale with workload, not with channel count
A live channel produces no FFmpeg load by itself; clip requests do. Stream-copy clips are cheap; reframing, watermarking, burned-in captions, and transcription are heavy.

| Stage | Approach |
|---|---|
| Pilot | One shared always-on worker; add another by hand when needed (OPS-04) |
| Growth | Simple autoscaler in the orchestrator: create/destroy worker VMs via the provider API from queue signals, always keeping at least one warm (OPS-06) |
| Later | Worker types (CPU re-encode, transcription/GPU) (OPS-07) |

Signals: clip wait time (queued to started) above target for several minutes, or worker CPU above ~70% sustained, add a worker; workers idle for a while, remove extras. Thresholds come from the load test. A fresh server takes minutes to boot, so a warm worker is required for "seconds" clip expectations. Stopped servers are typically still billed; destroy them.

### Autoscaling approach
Autoscaling uses the **Vultr Cloud API** directly: the orchestrator calls `POST /v2/instances` to provision burst workers and `DELETE /v2/instances/{id}` after graceful drain. No Kubernetes or managed autoscaler service is used. Media nodes are never auto-scaled down (24/7 channel = always on).

### Later stages
- **Stage 2:** dual ingest for critical channels, warm spare, worker autoscaler, Postgres HA, Redis HA.
- **Stage 3:** more channels, multi-region (India, Europe, US), central control plane, regional media, placement service.
- **Stage 4 (Enterprise):** tenant-aware placement, dedicated clusters/buckets/DB, priority processing, SLAs, GPU/AI workers.

## 18. Build boundaries (what NOT to do yet)

- No second cloud provider — Vultr Cloud API handles all provisioning and autoscaling.
- No automated reconciler or multi-region placement until Growth.
- No dual ingest, dedicated clusters, or custom roles until after the pilot / Enterprise.
- No restreaming unless the pilot channels ask for it.
- No transcription/AI until MVP clipping is solid and the cost is priced.
- No platforms beyond YouTube until Meta/others are justified by demand.

## 19. Known weaknesses and chosen solutions

| Weakness | Chosen solution | When |
|---|---|---|
| Local DVR lost if a node dies | Hybrid DVR: every completed segment shipped to R2; only the unshipped tail is at risk | MVP |
| Node failure causes a visible outage on a 24/7 channel | MVP: fast detection, clear status, quick re-provisioning from spare/scripts. Then dual ingest | MVP / first post-pilot upgrade |
| Bandwidth is the real limit | Capacity formula, per-node bandwidth tracking and alerts, viewer caps, choose shipping vs restreaming at high bitrate, host with adequate bandwidth | MVP |
| Restreaming is fragile and bandwidth-hungry | Optional, off by default; if enabled, FFmpeg copy mode under a supervisor, preferably off the media node | Growth |
| R2 lifecycle deletion is not exact | App enforces the window; own sweeper; lifecycle only as safety net | MVP |
| Live viewing does not scale like a CDN | Live view limited to authenticated clippers with a cap; public content is clips only via CDN | MVP |
| Platform approvals gate publishing | Start YouTube audit and Meta review during MVP; UI explains private-until-audited | MVP / Pilot |
| Transcription cost for 24/7 audio | Price per audio-hour first; make it opt-in and metered | Growth |
| Capacity numbers are estimates | `LOAD_TEST_PLAN.md`, including a multi-week soak | Before scaling |
| Risk of over-building | Section 18 and the staged build order | Always |

## 20. Decisions still open (section 21 lists questions)

1. Segment length (upload cost vs "clip last N seconds" wait).
2. Local read path (authenticated internal node endpoint vs shipping-only reads).
3. Dual-ingest reconciliation design.
4. Signal-quality probe location (on node vs separate host).

## 21. Open questions (resolve and record before building the affected area)

| # | Question | Blocks |
|---|---|---|
| 1 | Exact MediaMTX version and its recording options (format, segment length, path template, delete-after) | DVR-01 |
| 2 | MediaMTX auth mode for publish/read (internal, HTTP callback, JWT) | STRM-01/02 |
| 3 | Which hooks/events are reliable enough to drive state; failure/retry semantics | MEDIA-08 |
| 4 | Low-latency playback choice (WebRTC vs LL-HLS), including the AAC audio issue | CLIP-01 |
| 5 | Segment length and its effect on upload operations and clip freshness | DVR-07, CLIP-02 |
| 6 | Internal node endpoint design for local-first segment reads | DVR-09 |
| 7 | Bitrate/protocol of the pilot channels; does the provider count inbound traffic; overage rate | Sizing |
| 8 | Do pilot channels need restreaming | DEST-* |
| 9 | Queue technology | OPS-* |
| 10 | Auth provider; payment provider | AUTH-*, BILL-* |
| 11 | Max clip duration and caps per plan | CLIP-*, BILL-* |
| 12 | Current platform limits and approval timelines (YouTube quota/audit, Meta review, media specs) | PUB-* |
| 13 | Legal requirements for news content in target markets | Launch |
