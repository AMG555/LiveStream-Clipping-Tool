# ClippingTool — Production Architecture

**Version:** 1.0  
**Status:** Baseline production design  
**Stack:** SvelteKit + Rust/Axum + PostgreSQL + Redis + MediaMTX + FFmpeg + NVMe + Cloudflare R2

---

## Table of contents

1. [Final architecture diagram](#1-final-architecture-diagram)
2. [Three-plane architecture](#2-three-plane-architecture)
3. [Control plane detail](#3-control-plane)
4. [Media plane detail](#4-media-plane)
5. [Processing plane detail](#5-processing-plane)
6. [Frontend](#6-frontend)
7. [Rust backend](#7-rust-backend)
8. [PostgreSQL — source of truth](#8-postgresql)
9. [Multi-tenancy](#9-multi-tenancy)
10. [Authentication and authorization](#10-authentication-and-authorization)
11. [MediaMTX cluster](#11-mediamtx-cluster)
12. [Channel assignment](#12-channel-assignment)
13. [MediaMTX capacity](#13-mediamtx-capacity)
14. [NVMe rolling buffer](#14-nvme-rolling-buffer)
15. [Database segment tracking](#15-database-segment-tracking)
16. [Instant clipping](#16-instant-clipping)
17. [FFmpeg worker cluster](#17-ffmpeg-worker-cluster)
18. [Separate FFmpeg queues](#18-separate-ffmpeg-queues)
19. [FFmpeg node capacity](#19-ffmpeg-node-capacity)
20. [GPU (Phase 2)](#20-gpu-phase-2)
21. [Cloudflare R2](#21-cloudflare-r2)
22. [YouTube / Facebook distribution](#22-youtube--facebook-distribution)
23. [Multiple simultaneous editors](#23-multiple-simultaneous-editors)
24. [Concurrency protection](#24-concurrency-protection)
25. [Media node lifecycle](#25-media-node-lifecycle)
26. [FFmpeg worker lifecycle](#26-ffmpeg-worker-lifecycle)
27. [Horizontal scaling](#27-horizontal-scaling)
28. [Adding a channel — what happens](#28-adding-a-channel)
29. [Adding an FFmpeg server — what happens](#29-adding-an-ffmpeg-server)
30. [Adding an API instance — what happens](#30-adding-an-api-instance)
31. [What NOT to deploy initially](#31-what-not-to-deploy-initially)
32. [Initial infrastructure spec](#32-initial-infrastructure-spec)
33. [Provider strategy](#33-provider-strategy)
34. [Technology stack summary](#34-technology-stack-summary)

---

## 1. Final architecture diagram

```
                                      INTERNET
                                         │
                                         ▼
                              ┌─────────────────────┐
                              │     CLOUDFLARE      │
                              │                     │
                              │ DNS / WAF / TLS     │
                              │ Pages / CDN         │
                              │ R2 Object Storage   │
                              └──────────┬──────────┘
                                         │
                              HTTPS / WebSocket / SSE
                                         │
                                         ▼
                         ┌─────────────────────────────┐
                         │       CONTROL PLANE         │
                         │                             │
                         │     SvelteKit Frontend      │
                         │             │               │
                         │             ▼               │
                         │       Rust + Axum API       │
                         └─────────────┬───────────────┘
                                       │
                     ┌─────────────────┼─────────────────┐
                     │                 │                 │
                     ▼                 ▼                 ▼
              ┌────────────┐    ┌────────────┐    ┌──────────────┐
              │ PostgreSQL │    │   Redis    │    │ Auth / RBAC  │
              │            │    │            │    │              │
              │ RLS        │    │ Job Queue  │    │ Sessions/JWT │
              │ Tenant DB  │    │ Cache      │    │ MFA          │
              └────────────┘    └─────┬──────┘    └──────────────┘
                                       │
                 ┌─────────────────────┴──────────────────────┐
                 │                                            │
                 ▼                                            ▼
       ┌──────────────────────┐                   ┌──────────────────────┐
       │      MEDIA PLANE     │                   │   PROCESSING PLANE   │
       │                      │                   │                      │
       │     MediaMTX-01      │                   │     FFmpeg-01        │
       │        + NVMe        │                   │        + NVMe        │
       │                      │                   │                      │
       │     MediaMTX-02      │                   │     FFmpeg-02        │
       │        + NVMe        │                   │        + NVMe        │
       │                      │                   │                      │
       │     MediaMTX-N       │                   │     FFmpeg-N         │
       │        + NVMe        │                   │                      │
       │         ...          │                   │        ...           │
       └──────────┬───────────┘                   └──────────┬───────────┘
                  │                                          │
                  ▼                                          ▼
          YouTube / Facebook                           Cloudflare R2
          Other destinations                           Clips / Assets
                                                       Recordings
                                                       Thumbnails
```

---

## 2. Three-plane architecture

The most important architectural decision. Each plane has separate
responsibilities, separate hardware, and independent scaling.

### Why three planes?

| Without separation | With separation |
|---|---|
| FFmpeg transcoding starves live stream I/O | Processing plane is isolated |
| Adding an API instance affects media capacity | Each plane scales independently |
| A media node failure breaks clip export | Planes fail independently |
| One big server handles everything | Planes can be on different hardware classes |

---

## 3. Control plane

```
SvelteKit
    ↓
Rust/Axum (stateless)
    ↓
PostgreSQL (port 5432, RLS)
Redis (TCP rediss://)
Supabase Auth (RS256 JWT)
```

**Responsible for:**
- Users, organizations, RBAC
- Streams, assets, clips, destinations
- Publishing jobs, processing jobs
- MediaMTX orchestration
- Worker orchestration
- Billing (Phase 2)
- Audit logs

**Does NOT process video.**

---

## 4. Media plane

```
MediaMTX
   +
NVMe
   +
Media Agent (sidecar)
```

**Responsible for:**
- RTMP/HLS ingest
- Stream routing
- Live playback (HLS)
- Forwarding to YouTube/Facebook
- Rolling DVR (1-min .ts segments)
- Stream health monitoring
- Reporting segments to control plane

**Does not run the Rust API or FFmpeg workloads.**

---

## 5. Processing plane

```
Redis (BLPOP)
  ↓
FFmpeg workers
  ↓
R2
```

**Responsible for:**
- Clip extraction (stream copy)
- Trimming, concatenation
- Cropping, scaling
- Branding / overlay
- Transcoding
- Thumbnails
- Output generation

**Scales independently of MediaMTX.**

---

## 6. Frontend

Stack:
```
SvelteKit 5
TypeScript
Tailwind CSS
```

Hosted on Cloudflare Pages.

Communication:
```
HTTPS   → Rust API (REST/JSON)
WSS/SSE → Rust API (real-time job status)
HLS     → MediaMTX node (internal preview playback)
```

The frontend **never directly accesses:**
- PostgreSQL
- Redis
- FFmpeg
- MediaMTX Control API (port 9997)

---

## 7. Rust backend

```
Rust 1.75+
Axum 0.7
Tokio 1
SQLx 0.7 (PostgreSQL)
Serde 1
Tracing 0.1
```

Module structure:
```
backend/
├── auth/           (JWT validation, RBAC, webhook tombstone)
├── organizations/  (org CRUD, member management)
├── users/          (profile, data rights)
├── roles/          (role management — Phase 2)
├── streams/        (stream lifecycle)
├── media_nodes/    (node registration, heartbeat)
├── media_orchestrator/ (placement, reconciler, providers)
├── recordings/     (segment ingestion)
├── assets/         (upload URLs, asset metadata)
├── clips/          (5 clip modes, segment resolver)
├── branding/       (presets — Phase 2)
├── destinations/   (YouTube/Facebook credentials)
├── publishing/     (publish jobs)
├── notifications/  (SSE stream)
├── audit/          (audit log — Phase 2)
├── jobs/           (processing job tracking)
├── metrics/        (system metrics API)
├── consent/        (DPDP consent records)
├── data_rights/    (DPDP data requests)
└── infrastructure/ (router, state, middleware, rate limit, security)
```

The API is **stateless**. Any number of instances can run simultaneously:
```
Cloudflare L7
     │
     ├── api-01:8080
     ├── api-02:8080
     └── api-03:8080
```

---

## 8. PostgreSQL

PostgreSQL is the **source of truth** for all application state.

Critical requirement: **port 5432 only.** Never use Supabase's port 6543
(PgBouncer transaction pooler silently strips `SET LOCAL`, breaking RLS).

Key tables:

```sql
-- Identity
organizations, users, memberships, roles, permissions

-- Media
streams, stream_credentials, media_nodes

-- Recording
recordings, recording_segments

-- Content
assets, clips, clip_versions

-- Branding
branding_presets

-- Distribution
destinations, destination_credentials, publishing_jobs

-- Operations
notifications, audit_logs, processing_jobs

-- Compliance
consent_records, data_rights_requests
```

---

## 9. Multi-tenancy

Every tenant-owned object contains `organization_id`.

Example:
```sql
clips
  id                UUID PRIMARY KEY
  organization_id   UUID NOT NULL       -- tenant boundary
  source_asset_id   UUID
  created_by        UUID
  status            TEXT
  ...
```

Three isolation layers:

```
Layer 1: Rust authorization
  → Check JWT → Verify org membership → Check role
         ↓
Layer 2: PostgreSQL RLS
  → SET LOCAL jwt.claims.org_id = $org_id
  → Policies filter every query automatically
         ↓
Layer 3: R2 object namespace + presigned URLs
  → org/<org-id>/<type>/...
  → Presigned URLs scoped to org namespace
```

R2 namespace:
```
org/<org-id-1>/
  assets/
  recordings/
  clips/
  thumbnails/

org/<org-id-2>/
  assets/
  ...
```

A user **never receives permanent bucket credentials.**

---

## 10. Authentication and authorization

Model:
```
User
  ↓
Supabase Auth JWT (RS256, aud: "authenticated")
  ↓
Organization membership
  ↓
Role (Owner / Administrator / Editor / Publisher)
  ↓
Permission check
  ↓
Resource authorization
```

**Critical security rules:**
- Any JWT with `role: service_role` → HTTP 403 (rejected at middleware)
- `AUTH_DEV_BYPASS=true` → compile-time blocked in release builds
- JWKS fetched once at startup, refreshed on unknown `kid`

Permission matrix (Phase 2 granular permissions):
```
stream.read / stream.manage
asset.read / asset.create / asset.delete
clip.create / clip.export
publish.create / publish.execute
organization.manage / users.manage
```

---

## 11. MediaMTX cluster

Think: **MediaMTX Node Pool** (not one server).

```
MediaMTX Node Pool
├── MTX-01  (region: eu-west-1, capacity: 20, active: 18)
├── MTX-02  (region: eu-west-1, capacity: 20, active:  7)
├── MTX-03  (region: eu-west-1, capacity: 25, active: 21)
└── MTX-04  (region: us-east-1, capacity: 20, active:  4)
```

Each node runs:
- MediaMTX binary
- Local NVMe
- ClippingTool media agent (sidecar)
- Monitoring

The control plane knows per node:
```
media_node_id, region, capacity_streams, active_streams,
aggregate_bitrate, disk_usage, cpu_percent, memory_percent,
network_mbps, health, state, last_heartbeat_at
```

---

## 12. Channel assignment

```
Create Stream
      ↓
Rust Scheduler
      ↓
SELECT active nodes in region ordered by load
      ↓
Capacity check (active < capacity × 0.7)
      ↓
Assign stream → write active_media_node_id
      ↓
Configure MediaMTX path via API
      ↓
Return RTMP ingest URL
```

Target: keep nodes at **70% of tested capacity** (not 100%).

---

## 13. MediaMTX capacity

**Conservative scheduling target: ~20 active 1080p channels per node**

Server class for each node:
```
8–16 CPU cores
32–64 GB RAM
~2 TB enterprise NVMe
1 Gbps network
```

**20 is a scheduling target, not a hard MediaMTX limit.** Benchmark your
actual bitrate, resolution, FPS, recording, and forwarding load before
setting `CAPACITY_STREAMS`. Keep nodes at ~70% of tested capacity.

---

## 14. NVMe rolling buffer

MediaMTX writes 1-minute .ts segments to local NVMe:

```
/mnt/nvme/recordings/
  stream-<id>/
    2025-01-01T11-15-00.ts   (minute 0)
    2025-01-01T11-16-00.ts   (minute 1)
    2025-01-01T11-17-00.ts   (minute 2)
    ...
```

DVR window: **24–72 hours** depending on tenant plan.

Background archiver continuously moves old segments:
```
NVMe (hot, ≤ 72h)  →  R2 (durable, long-term)
```

The NVMe is **hot/temporary**. R2 is **durable**.

---

## 15. Database segment tracking

Never rely solely on filenames. Track every segment in PostgreSQL:

```sql
recording_segments
  id              UUID
  organization_id UUID
  stream_id       UUID
  media_node_id   UUID
  start_time      TIMESTAMPTZ
  end_time        TIMESTAMPTZ
  duration_ms     BIGINT
  storage_path    TEXT      -- NVMe path or R2 key
  size            BIGINT
  status          TEXT      -- local | archived | archived_only
```

When an editor requests a clip `11:15:00 → 11:18:00`, the Rust segment
resolver queries `recording_segments` to find the exact `.ts` files needed —
no filesystem scanning required.

---

## 16. Instant clipping

**Path A (fast, cheap): stream copy**

No transforms requested → stream copy (no re-encode):
```
.ts segments
    ↓
FFmpeg concat
    ↓
-c copy (stream copy)
    ↓
MP4
    ↓
R2
```
Time: seconds. CPU cost: near-zero.

**Path B (slower, expensive): full transcode**

User requests crop / logo / text overlay / resize:
```
.ts segments
    ↓
FFmpeg decode
    ↓
filter graph (crop, scale, overlay, text)
    ↓
encode (H.264)
    ↓
MP4
    ↓
R2
```
Time: 30s–5 min. CPU cost: significant.

**Always use Path A when no transform is needed.** This is the core cost
optimisation for the processing plane.

---

## 17. FFmpeg worker cluster

```
FFmpeg Worker Pool
├── FF-copy-01   (pool: copy)
├── FF-copy-02   (pool: copy)
├── FF-cpu-01    (pool: cpu)
└── FF-thumb-01  (pool: thumbnail)
```

All workers consume from Redis via BLPOP. One persistent TCP connection
per worker process — not one connection per job.

```
Redis
  │
  ├── ct:queue:clip-copy      → FF-copy-01, FF-copy-02
  ├── ct:queue:clip-transcode → FF-cpu-01
  └── ct:queue:thumbnail      → FF-thumb-01
```

---

## 18. Separate FFmpeg queues

Queue separation prevents priority inversion:

```
ct:queue:clip-copy           (fast copy jobs)
ct:queue:clip-transcode      (slow CPU jobs)
ct:queue:thumbnail           (very fast)
ct:queue:media-processing    (general)
ct:queue:webhooks            (HTTP delivery)
ct:queue:dead-letter         (failed jobs)
```

A publisher requesting a clip export doesn't wait behind a bulk batch
transcoding operation running on the same queue.

---

## 19. FFmpeg node capacity

### Copy / remux workload (I/O bound)
```
20–50+ concurrent lightweight jobs per server
(limited by R2 upload bandwidth and NVMe read speed)
```

### Transcoding (CPU bound)
```
4–8 concurrent 1080p CPU transcodes per 16-core server
(limited by CPU; do not run > 70% sustained)
```

Benchmark first. Then adjust `CONCURRENCY_CLIP_COPY` and `CONCURRENCY_TRANSCODE`.

---

## 20. GPU (Phase 2)

Not deployed in MVP. Add when CPU transcoding becomes a bottleneck.

```
transcode.cpu  →  CPU worker pool  (existing)
transcode.gpu  →  GPU worker pool  (Phase 2)
```

GPU hardware: Vultr GPU instances (NVIDIA A16, A40 where available) — evaluate cost per transcode-hour before committing.

Keep GPUs optional until workload justifies them. CPU workers are cheaper
at low volumes.

---

## 21. Cloudflare R2

R2 is the **durable media layer**:

```
Uploaded assets
Finished clips
Thumbnails
Archived recordings
Exports
```

Object namespace: `org/<org-id>/<type>/<id>/...`

Zero egress fees when served via Cloudflare CDN. Cost: ~$0.015/GB/month.

Users **never** receive permanent bucket credentials. All access via
presigned URLs (15-minute TTL, server-generated only).

---

## 22. YouTube / Facebook distribution

Live path:
```
Broadcaster encoder
       ↓
MediaMTX (RTMP ingest, port 1935)
       ├──────────→ YouTube RTMP
       └──────────→ Facebook RTMP
                    Other destinations
```

The control plane stores RTMP destination credentials (encrypted at rest).
The media agent configures forwarding via the MediaMTX API.

ClippingTool does **not** require Cloudflare Stream for live distribution.
Cloudflare handles: frontend, API protection, DNS, WAF, R2, CDN.
MediaMTX handles: live ingest and distribution.

---

## 23. Multiple simultaneous editors

The architecture supports unlimited concurrent editors. Export requests
are asynchronous jobs:

```
Editor A ─┐
Editor B ─┤
Editor C ─┼──→ Rust API → Redis → FFmpeg → R2 → SSE → Editor
Editor D ─┤
Editor E ─┘
```

Each editor's export is an independent job. One editor's heavy export
doesn't block another editor's request.

Clip operations (create, update, delete) are protected by optimistic locking.

---

## 24. Concurrency protection

For shared clip editing:

```sql
clips
  version     BIGINT   -- incremented on every update
  updated_at  TIMESTAMPTZ
```

Optimistic locking flow:
```
Editor A loads clip version 5
Editor B loads clip version 5

Editor A saves → UPDATE ... WHERE version = 5 → sets version = 6

Editor B tries to save version 5
       ↓
   rows_affected = 0
       ↓
   HTTP 409 Conflict
       ↓
   Editor B re-fetches and merges
```

Prevents silent overwrites in collaborative SaaS scenarios.

---

## 25. Media node lifecycle

```
PROVISIONING → ACTIVE → DRAINING → MAINTENANCE → ACTIVE
                              └────────────────→ OFFLINE
```

| State | New streams? | Existing streams? |
|---|---|---|
| PROVISIONING | No | None yet |
| ACTIVE | ✅ Yes | Normal |
| DRAINING | ❌ No | Continue until ended |
| MAINTENANCE | ❌ No | None (active=0) |
| OFFLINE | ❌ No | None |

DRAINING enables **non-disruptive maintenance**:
1. Set `DRAINING` → new streams go elsewhere
2. Wait for `active_streams = 0`
3. Set `MAINTENANCE` → safely maintain the node
4. Set `ACTIVE` → resume taking streams

---

## 26. FFmpeg worker lifecycle

```
READY → BUSY → DRAINING → OFFLINE
```

| State | New jobs? | In-flight jobs? |
|---|---|---|
| READY | ✅ Yes | — |
| BUSY | ✅ Yes | Running |
| DRAINING | ❌ No | Finish current |
| OFFLINE | ❌ No | None |

Drain workers before maintenance. Jobs already running finish.
New jobs are picked up by other READY workers.

---

## 27. Horizontal scaling

```
         SCALE INDEPENDENTLY

    ┌──────────────────┐
    │    Rust API       │   Stateless — add instances freely
    │ +1 / +2 / +N     │
    └──────────────────┘

    ┌──────────────────┐
    │    MediaMTX      │   Scale by active stream count
    │ +1 / +2 / +N     │
    └──────────────────┘

    ┌──────────────────┐
    │    FFmpeg        │   Scale by job queue depth
    │ +1 / +2 / +N     │
    └──────────────────┘
```

You don't need to add one FFmpeg server every time you add one MediaMTX node.
Each plane scales according to its **own workload**.

---

## 28. Adding a channel

```
Existing:

MTX-01: A B C D E F G H   (8 channels)
MTX-02: I J K L           (4 channels)

Add channel M
       ↓
Scheduler selects MTX-02 (lower load)
       ↓
Configure MediaMTX path on MTX-02
       ↓
Return RTMP URL: rtmp://mtx-02.example.com:1935/live/M
```

**A B C D E F G H I J K L are completely unaffected.**
No restart. No migration.

---

## 29. Adding an FFmpeg server

```
FF-01: busy (queue depth growing)

       ↓ Provision FF-02

Register worker (heartbeat to control plane)
       ↓
Health check passes
       ↓
READY state
       ↓
Redis distributes new BLPOP consumers
       ↓
FF-02 starts picking up jobs
```

Existing jobs on FF-01 continue uninterrupted.

---

## 30. Adding an API instance

```
Cloudflare
    ↓
api-01  api-02  (existing)
                     ↓ Add api-03
api-01  api-02  api-03
```

Because the API is stateless, adding an instance doesn't affect:
- Live channels (media plane is independent)
- Active processing jobs (processing plane is independent)
- Database state (shared PostgreSQL)
- Redis state (shared Redis)

---

## 31. What NOT to deploy initially

Avoid the following until actual scale requires them:

```
❌ Kubernetes
❌ Kafka / complex event streaming
❌ Service mesh
❌ Microservices for everything
❌ Multi-region database (active-active)
❌ Active-active MediaMTX across regions
❌ GPU fleet
❌ Serverless functions for API
```

The system is already distributed where it matters:
- API: stateless, horizontally scalable
- Media: pool of MediaMTX nodes
- Processing: pool of FFmpeg workers
- Storage: R2 (globally distributed)
- Database: managed PostgreSQL (HA)
- Queue: managed Redis (HA)

Adding Kubernetes or Kafka at MVP scale adds operational complexity
without meaningful benefit.

---

## 32. Initial infrastructure spec

### MVP — Vultr Mumbai (~$144/month)

The **locked MVP deployment target** for initial production. Chosen for:
- Strong NVMe specs in the `bom` (Mumbai) region
- Predictable monthly pricing
- No egress fees when combined with Cloudflare R2

| Server | Plan | vCPU | RAM | NVMe | Cost |
|---|---|---|---|---|---|
| **media-node-01** | vc2-4c-8gb | 4 | 8 GB | 160 GB | ~$48/mo |
| **worker-01** | vc2-4c-8gb | 4 | 8 GB | 160 GB | ~$48/mo |
| **Managed: Supabase** | Pro / Starter | — | — | — | $0–25/mo |
| **Managed: Upstash** | Pay-per-use | — | — | — | ~$0–5/mo |
| **Cloudflare** | R2 + Pages + CDN | — | — | — | ~$0–10/mo |
| **Total** | | | | | **~$96–136/mo** |

**media-node-01 configuration:**
```
CAPACITY_STREAMS=2     (pilot sizing: 2 streams @ 6 Mbps)
DVR_RETENTION_HOURS=12 (local NVMe hot tier: ~65 GB; 12h–48h archived in R2)
WORKER_POOL_TYPE=all   (handles RTMP ingest, HLS, forwarding, recording)
```

**worker-01 configuration:**
```
WORKER_POOL_TYPE=all   (handles copy, transcode, thumbnail — all queues)
MAX_CONCURRENCY=4      (4 vCPU limit)
```

**Scale path (no architecture changes):**
```
Add media-node-02  →  16 streams available, isolated failure domains
Add worker-02      →  8 concurrent jobs, queue depth halved
Add api-02         →  stateless — just add an instance
```

### General server classes (post-MVP)

### MediaMTX nodes
```
8–16 CPU cores
32–64 GB RAM
~2 TB enterprise NVMe
1 Gbps network
```

Two nodes give you a second media capacity domain. New streams are
spread across both. MTX-01 failure affects only its current streams.

### FFmpeg workers
```
16–32 CPU cores
64 GB RAM
1–2 TB NVMe (temp workspace)
1 Gbps network
```

Handle both copy and transcode pools initially. Split to separate servers
when queue depth shows sustained backlog.

### Rust API (× 2 for HA)
```
4–8 vCPU
8–16 GB RAM
100+ GB SSD
```

Run at least two instances behind a load balancer in production.
Each instance is stateless — no data migration needed to add the second.

### PostgreSQL

Managed (Supabase Pro or equivalent). Automated backups, HA included.

### Redis

Managed (Upstash Redis, TCP `rediss://`). HA, persistence configured per environment.
**Do not use Upstash HTTP REST endpoint** — BLPOP requires TCP.

### Cloudflare R2

No server to provision. Pay-as-you-go storage. ~$0.015/GB/month stored.

---

## 33. Provider strategy

### MVP: Vultr Mumbai

**Vultr** is the locked MVP provider:
- `bom` region = Mumbai, IN — suitable for South Asia and global latency
- `vc2-4c-8gb` for media nodes (4 vCPU, 8 GB, 160 GB NVMe, ~$48/mo)
- `vc2-4c-8gb` for FFmpeg workers (4 vCPU, 8 GB, 160 GB NVMe, ~$48/mo)
- Terraform provider available: `registry.terraform.io/providers/vultr/vultr`
- Provision scripts in `clippingtool-infra/scripts/provision-*.sh`
- Terraform in `clippingtool-infra/terraform/environments/mvp-vultr/`

### Scale-up: Vultr larger plans

Additional Vultr plans for growing workloads:
- `vhp-8c-16gb` (8 vCPU / 16 GB / 350 GB NVMe — ~$96/mo)
- `vhp-16c-32gb` (16 vCPU / 32 GB / 640 GB NVMe — ~$192/mo)
- Provision via Vultr Cloud API (same API used for autoscaling)
- International coverage via Vultr London, Singapore, New York

### Recommendation

**Benchmark actual MediaMTX + FFmpeg workloads before committing to a plan.**
Advertised core counts do not always predict media server throughput.
Run `make bench-worker` and `make bench-media-node` on real hardware first.

### Control plane

Vultr Cloud Compute (vc2-2c-4gb) for API servers.
Managed PostgreSQL (Supabase) and managed Redis (Upstash) reduce operational burden.

### Storage

Cloudflare R2 for all media objects (zero egress to Cloudflare CDN).

---

## 34. Technology stack summary

| Layer | Choice | Rationale |
|---|---|---|
| Frontend | **SvelteKit 5 + TypeScript** | Fast, modern, Cloudflare Pages compatible |
| UI styling | **Tailwind CSS** | Utility-first, consistent design system |
| API | **Rust + Axum + Tokio** | Zero-cost async, memory safe, low resource usage |
| Database | **PostgreSQL 15+** | ACID, RLS, proven multi-tenant isolation |
| Tenant isolation | **org_id + PostgreSQL RLS + Rust auth** | Three independent layers |
| Cache / queue | **Redis (TCP, rediss://)** | BLPOP-native, widely supported |
| Live media | **MediaMTX** | RTMP/HLS/RTSP/WebRTC, simple cluster model |
| Hot storage | **Local enterprise NVMe** | DVR rolling buffer, fast FFmpeg reads |
| Video processing | **FFmpeg** | Industry standard, every codec/filter |
| Durable storage | **Cloudflare R2** | Zero egress + S3 API compatible |
| CDN / frontend | **Cloudflare Pages + CDN** | Same account as R2, global edge |
| Live delivery | **MediaMTX → YouTube/Facebook** | Direct RTMP push, no intermediary |
| API communication | **REST/JSON + WebSocket/SSE** | Simple, browser-compatible |
| Monitoring | **Prometheus-compatible + structured logs** | Standard observability stack |
| Authentication | **Supabase Auth (RS256 JWT)** | Managed identity, no password handling |
| Deployment | **Dedicated/VPS + managed DB/Redis + Cloudflare** | Cost-effective, operational simplicity |
| Orchestration | **Rust control plane + Redis queues** | No Kubernetes in MVP |
| Containerisation | **Docker/OCI** | Consistent deployments |
| Kubernetes | **No** | Autoscaling via Vultr Cloud API instead |

---

## Architecture in one sentence

> **Cloudflare/SvelteKit handles the user-facing SaaS layer; Rust/Axum is the
> stateless multi-tenant control plane; PostgreSQL is the authoritative tenant
> database; Redis handles asynchronous work; MediaMTX/NVMe forms an independently
> scalable live-media cluster; FFmpeg/NVMe forms an independently scalable
> processing cluster; and R2 provides durable media storage.**

## The most important operational rule

> **Adding a MediaMTX node, FFmpeg worker, or Rust API instance is additive.
> Existing live channels and active processing jobs are never migrated simply
> to rebalance capacity.**
