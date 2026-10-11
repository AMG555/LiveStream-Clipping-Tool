# ClippingTool — Architecture

> **One-sentence summary:**
> Cloudflare/SvelteKit handles the user-facing SaaS layer, Rust/Axum is the stateless
> multi-tenant control plane, PostgreSQL is the authoritative tenant database, Redis handles
> asynchronous work, MediaMTX/NVMe forms an independently scalable live-media cluster,
> FFmpeg/NVMe forms an independently scalable processing cluster, and R2 provides durable
> media storage.

---

## Table of contents

1. [System overview](#1-system-overview)
2. [Global multi-region topology](#2-global-multi-region-topology)
3. [Three-plane architecture](#3-three-plane-architecture)
4. [Control plane](#4-control-plane)
5. [Media plane](#5-media-plane)
6. [Processing plane](#6-processing-plane)
7. [Frontend](#7-frontend)
8. [Rust backend structure](#8-rust-backend-structure)
9. [PostgreSQL schema overview](#9-postgresql-schema-overview)
10. [Multi-tenancy model](#10-multi-tenancy-model)
11. [Authentication and authorization](#11-authentication-and-authorization)
12. [MediaMTX cluster](#12-mediamtx-cluster)
13. [Geo-aware placement scoring](#13-geo-aware-placement-scoring)
14. [Channel assignment](#14-channel-assignment)
15. [MediaMTX capacity planning](#15-mediamtx-capacity-planning)
16. [NVMe rolling buffer](#16-nvme-rolling-buffer)
17. [Recording segment tracking](#17-recording-segment-tracking)
18. [Instant clipping](#18-instant-clipping)
19. [FFmpeg worker cluster](#19-ffmpeg-worker-cluster)
20. [FFmpeg queue separation](#20-ffmpeg-queue-separation)
21. [FFmpeg capacity planning](#21-ffmpeg-capacity-planning)
22. [GPU roadmap](#22-gpu-roadmap)
23. [Cloudflare R2 strategy](#23-cloudflare-r2-strategy)
24. [YouTube / Facebook distribution](#24-youtube--facebook-distribution)
25. [Multiple simultaneous editors](#25-multiple-simultaneous-editors)
26. [Concurrency and optimistic locking](#26-concurrency-and-optimistic-locking)
27. [Media node lifecycle](#27-media-node-lifecycle)
28. [FFmpeg worker lifecycle](#28-ffmpeg-worker-lifecycle)
29. [Horizontal scaling model](#29-horizontal-scaling-model)
30. [Adding a channel — zero disruption](#30-adding-a-channel--zero-disruption)
31. [Adding an FFmpeg server — zero disruption](#31-adding-an-ffmpeg-server--zero-disruption)
32. [Adding an API instance — zero disruption](#32-adding-an-api-instance--zero-disruption)
33. [What is NOT deployed at MVP](#33-what-is-not-deployed-at-mvp)
34. [Initial infrastructure sizing](#34-initial-infrastructure-sizing)
35. [Provider strategy](#35-provider-strategy)
36. [Reliability model](#36-reliability-model)
37. [HA future: backup inputs and failover](#37-ha-future-backup-inputs-and-failover)
38. [Technology stack reference](#38-technology-stack-reference)

---

## 1. System overview

```
                                      INTERNET
                                         │
                                         ▼
                              ┌─────────────────────┐
                              │     CLOUDFLARE      │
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
                         │  SvelteKit (Cloudflare Pages)│
                         │             │               │
                         │             ▼               │
                         │   Rust + Axum API (×N)      │
                         └─────────────┬───────────────┘
                                       │
                     ┌─────────────────┼─────────────────┐
                     │                 │                 │
                     ▼                 ▼                 ▼
              ┌────────────┐    ┌────────────┐    ┌──────────────────┐
              │ Supabase   │    │  Upstash   │    │  Supabase Auth   │
              │ PostgreSQL │    │  Redis TCP │    │  RS256 JWT       │
              │ RLS + RLS  │    │  Job Queue │    │  Postgres trigger│
              │ Tenant DB  │    │  Cache     │    │  user sync       │
              └────────────┘    └─────┬──────┘    └──────────────────┘
                                       │
                 ┌─────────────────────┴──────────────────────┐
                 │                                            │
                 ▼                                            ▼
       ┌──────────────────────┐                   ┌──────────────────────┐
       │      MEDIA PLANE     │                   │   PROCESSING PLANE   │
       │  MediaMTX-01 + NVMe  │                   │  FFmpeg-01 + NVMe    │
       │  MediaMTX-02 + NVMe  │                   │  FFmpeg-02 + NVMe    │
       │  MediaMTX-N  + NVMe  │                   │  FFmpeg-N            │
       │  (globally distributed)                  │  (region-co-located) │
       └──────────┬───────────┘                   └──────────┬───────────┘
                  │                                          │
                  ▼                                          ▼
          YouTube / Facebook                           Cloudflare R2
          Other destinations                      Clips / Recordings / Assets
```

---

## 2. Global multi-region topology

MediaMTX nodes and FFmpeg workers are distributed globally. Each node is assigned to a
**region** and a **processing region**. The placement scheduler uses 5-dimension scoring
to route new streams to the nearest/best node.

```
INDIA REGION (in-south-1)
  MTX-IN-01 (Mumbai)
  MTX-IN-02 (Mumbai)  ──→ FF-IN-01 ──→ R2
     ↑ RTMP from IN/SA broadcasters

SINGAPORE REGION (ap-southeast-1)
  MTX-SG-01 (Singapore) ──→ FF-SG-01 ──→ R2
     ↑ RTMP from SEA/AU broadcasters

EUROPE REGION (eu-west-1)
  MTX-EU-01 (Frankfurt)
  MTX-EU-02 (Amsterdam) ──→ FF-EU-01 ──→ R2
     ↑ RTMP from EU/ME/AF broadcasters

US EAST REGION (us-east-1)
  MTX-US-01 (Ashburn)
  MTX-US-02 (New York)  ──→ FF-US-01 ──→ R2
     ↑ RTMP from Americas broadcasters
```

**All regions share the same Supabase PostgreSQL database and Upstash Redis.**
Only the media/processing planes are distributed.

**Placement scoring (5 dimensions):**
```
score = slot(35%) + cpu(20%) + network(20%) + disk(10%) + geo(15%)
```

Geo scoring priority:
1. Operator-measured `latency_profile` JSON lookup (P50 RTT per country)
2. Haversine distance from broadcaster coordinates
3. Country-match bonus (+12/15 if node country = broadcaster country)
4. Neutral fallback (7.5/15 when no location data)

Broadcaster country is extracted from Cloudflare's `CF-IPCountry` header at stream
creation time. Existing streams are **never migrated** when new nodes are added.

See [ADR-017](../adr/ADR-017-global-multi-region.md) for full rationale.

---

## 3. Three-plane architecture

The most important architectural decision is the separation into three independent planes.
Each plane scales, deploys, and fails independently.

| Plane | Components | Responsibility |
|---|---|---|
| Control | SvelteKit, Rust/Axum, Supabase PG, Upstash Redis, Supabase Auth | Business logic, orchestration, state |
| Media | MediaMTX, NVMe (globally distributed) | Live ingest, routing, HLS, DVR, forwarding |
| Processing | FFmpeg workers, Redis, NVMe (region co-located) | Clip extraction, transcoding, thumbnails, exports |

---

## 4. Control plane

```
SvelteKit → Rust/Axum → Supabase PostgreSQL + Upstash Redis + Supabase Auth
```

Responsible for:
- Users, organizations, RBAC
- Streams, assets, clips, destinations
- Publishing, jobs, billing (future), audit logs
- MediaMTX node orchestration
- Worker orchestration

**Does not process video.**

---

## 5. Media plane

```
MediaMTX + NVMe
```

Responsible for:
- RTMP ingest (port 1935)
- HLS ingest and playback (port 8888)
- Stream routing and forwarding to YouTube/Facebook
- Rolling DVR recording to local NVMe
- Stream health reporting
- Media-node state management

**Does not run Rust API or FFmpeg workloads.**

---

## 6. Processing plane

```
Redis → FFmpeg workers → R2
```

Responsible for:
- Clip extraction (`-c copy` stream copy path)
- Trimming, concatenation, cropping, scaling
- Branding overlays, text burns
- Transcoding (decode → filter → encode)
- Thumbnail extraction
- Output generation for exports

**Scales independently of MediaMTX.**

---

## 7. Frontend

Stack: **SvelteKit + TypeScript + Tailwind CSS**
Hosted on: **Cloudflare Pages**

Browser communicates with:
```
HTTPS        → Rust API  (REST/JSON)
WebSocket    → Rust API  (real-time job status)
SSE          → Rust API  (notifications, stream events)
HLS          → MediaMTX  (live playback via CDN)
```

The frontend **never** directly accesses:
- PostgreSQL
- Redis
- FFmpeg
- MediaMTX control API (port 9997)

---

## 8. Rust backend structure

```
clippingtool-api/src/
├── auth/           — JWT, sessions, MFA, password
├── organizations/  — org CRUD, settings
├── users/          — user profiles, invitations
├── roles/          — role definitions, permission sets
├── streams/        — stream credentials, RTMP keys
├── media_nodes/    — node registry, assignment scheduler
├── recordings/     — segment index, DVR management
├── assets/         — uploaded source files
├── clips/          — clip metadata, versions
├── branding/       — preset management
├── destinations/   — YouTube/Facebook credential management
├── publishing/     — publish job orchestration
├── notifications/  — real-time event delivery
├── audit/          — append-only audit log
├── jobs/           — processing job queue management
└── infrastructure/ — health, metrics, config
```

The API is **stateless**. Multiple instances can serve the same application behind a load balancer.

---

## 9. PostgreSQL schema overview

See [`ERD.md`](ERD.md) for the full entity-relationship diagram.

Key table groups:

**Identity & access**
`organizations`, `users`, `memberships`, `roles`, `permissions`

**Live media**
`streams`, `stream_credentials`, `media_nodes`, `recordings`, `recording_segments`

**Content**
`assets`, `clips`, `clip_versions`, `branding_presets`

**Distribution**
`destinations`, `destination_credentials`, `publishing_jobs`

**Operations**
`processing_jobs`, `notifications`, `audit_logs`

---

## 10. Multi-tenancy model

Every tenant-owned row contains `organization_id`.

Three-layer isolation:

```
Layer 1 — Rust authorization middleware (checks organization membership + role)
Layer 2 — PostgreSQL Row-Level Security (RLS policies per table)
Layer 3 — R2 object namespace + short-lived signed URLs
```

R2 namespace:
```
r2://clippingtool-media/
├── org/{organization_id}/assets/
├── org/{organization_id}/recordings/
├── org/{organization_id}/clips/
└── org/{organization_id}/thumbnails/
```

Users never receive permanent bucket credentials. All access is via time-limited signed URLs
generated by the Rust API.

---

## 11. Authentication and authorization

**Auth provider: Supabase Auth (RS256 JWT)**

See [ADR-016](../adr/ADR-016-supabase-auth-migration.md) for the full migration decision.

```
User → Supabase Auth → RS256 JWT (aud="authenticated") → Rust middleware
     → Organization membership → Role → Permission → Resource authorization
```

JWT validation chain:
```
Browser
  │
  └─ POST /v1/auth/... with Bearer <supabase-jwt>
        │
        ▼
   Rust middleware
        ├─ JWKS cache lookup (Supabase JWKS endpoint)
        ├─ RS256 signature verify
        ├─ exp / aud / iss checks
        ├─ service_role rejection (403 if role = "service_role")
        └─ auth_user_id → users table lookup → AuthUser
```

User lifecycle sync:
```
Supabase Auth (user signup)
       │
       ▼  (Postgres trigger — synchronous, no HTTP hop)
public.users INSERT (handle_supabase_auth_user_created)
       │
       ▼
User row exists before first API request
```

Roles (initial):
- `Owner` — full control including billing and org deletion
- `Administrator` — full control except billing
- `Editor` — create and edit clips, manage assets
- `Publisher` — publish and schedule; cannot create/delete

Permission granularity (future):
```
stream.read      stream.manage
asset.read       asset.create      asset.delete
clip.create      clip.export
publish.create   publish.execute
organization.manage              users.manage
```

---

## 12. MediaMTX cluster

MediaMTX nodes form a pool. Each node is independent:

```
MTX-01: 20 active channels, healthy
MTX-02:  8 active channels, healthy
MTX-03: 18 active channels, healthy
```

Each node runs:
- MediaMTX process
- Local NVMe for DVR storage
- Rust monitoring agent (heartbeat, segment reporter, Prometheus metrics)
- systemd unit files for process management

The Rust control plane maintains a registry per node:
`media_node_id`, `region`, `processing_region`, `country`, `city`, `latitude`, `longitude`,
`capacity_limit`, `active_streams`, `aggregate_bitrate`, `disk_usage_pct`, `cpu_pct`,
`memory_pct`, `health_state`, `network_quality_score`, `latency_profile`

---

## 13. Geo-aware placement scoring

When a stream is created, every healthy candidate node is scored across 5 dimensions:

```
Total score (0–100) = slot(35) + cpu(20) + network(20) + disk(10) + geo(15)
```

| Dimension | Weight | What it measures |
|---|---|---|
| Slot | 35% | Available stream capacity (1 − active/limit) |
| CPU | 20% | Current CPU headroom |
| Network | 20% | Network quality score × available bandwidth |
| Disk | 10% | NVMe write headroom |
| Geo | 15% | Proximity to broadcaster (latency profile → haversine → country match) |

The highest-scoring node is selected. If scores are tied, the node with the most
available slots wins. The `placement_score` and `broadcaster_country` are recorded
on the `streams` row for audit and analytics.

---

## 14. Channel assignment

When an administrator creates a channel:

```
Create Stream
      ↓
Rust Scheduler
      ↓
Query media_nodes WHERE state = 'ACTIVE' AND active_streams < capacity_limit
      ↓
Select node with lowest load (weighted by CPU, network, disk)
      ↓
Assign stream to selected node
      ↓
Return RTMP ingest URL for that node
```

Existing streams are **never moved** to rebalance capacity.

---

## 15. MediaMTX capacity planning

**Conservative scheduling target: ~20 active 1080p channels per node**

Reference hardware per node:
- 8–16 CPU cores
- 32–64 GB RAM
- Enterprise NVMe (2 TB+)
- 1 Gbps network

**This is a scheduling target, not a hard MediaMTX limit.**

Before production, benchmark your actual workload:
- Bitrate per stream
- Resolution and FPS
- Concurrent recording + forwarding
- NVMe write load

Target **70% of tested capacity** as the scheduling ceiling.

---

## 16. NVMe rolling buffer

```
MediaMTX → NVMe → 1-minute .ts segments
```

Directory layout per stream:
```
/data/recordings/
  stream-{id}/
    2025-01-15T11-15-00.ts
    2025-01-15T11-16-00.ts
    2025-01-15T11-17-00.ts
    ...
```

Retention:
- Local NVMe: 24–72 hours (configurable per org)
- Archived to R2 for longer-term storage
- Cleanup agent runs on a systemd timer

---

## 17. Recording segment tracking

Segments are indexed in PostgreSQL, not just on disk:

```sql
recording_segments (
  id               UUID PRIMARY KEY,
  organization_id  UUID NOT NULL,
  stream_id        UUID NOT NULL,
  media_node_id    UUID NOT NULL,
  start_time       TIMESTAMPTZ NOT NULL,
  end_time         TIMESTAMPTZ NOT NULL,
  duration_secs    REAL NOT NULL,
  storage_path     TEXT NOT NULL,
  size_bytes       BIGINT NOT NULL,
  status           TEXT NOT NULL  -- 'local' | 'archived' | 'deleted'
)
```

When an editor requests a clip from `11:15:00` to `11:18:00`, the Rust API queries
`recording_segments` to determine which `.ts` files are needed, where they live, and
whether they are on local NVMe or already in R2.

---

## 18. Instant clipping

**Stream copy path (preferred — no re-encoding):**

```
TS segments → FFmpeg concat → -c copy → MP4 → R2
```

Used when the user requests a clip with no transformations. Fast and cheap.

**Transcode path (when transformations are requested):**

```
TS segments → FFmpeg → decode → filter → encode → MP4 → R2
```

Used for: crop, scale, branding overlay, text burn, aspect ratio change (9:16 etc).

The distinction is critical for cost and latency. Always prefer the copy path unless
a transformation explicitly requires decode.

---

## 19. FFmpeg worker cluster

Workers are stateless consumers of Redis queues:

```
Redis
  ├── clip-copy        → FF-01, FF-02, FF-03 (lightweight, high parallelism)
  ├── clip-transcode   → FF-01, FF-02        (CPU-intensive, lower parallelism)
  ├── thumbnail        → any worker
  ├── media-processing → any worker
  └── publishing       → any worker
```

Workers register with the control plane on startup and send heartbeats. The control plane
monitors worker health and dead-letter queues.

---

## 20. FFmpeg queue separation

| Queue | Job type | Priority |
|---|---|---|
| `clip-copy` | Stream copy, remux | high |
| `clip-transcode` | Full re-encode with filters | normal |
| `thumbnail` | Frame extraction | normal |
| `media-processing` | Batch processing operations | low |
| `publishing` | RTMP push jobs | high |

Separate queues prevent a large batch transcode from blocking a publisher's urgent clip export.

---

## 21. FFmpeg capacity planning

**Copy/remux workload:** 20–50+ concurrent jobs (I/O-bound, not CPU-bound)

**Transcoding workload:** 4–8 concurrent 1080p CPU transcodes on a 16–32 core server

Reference hardware per worker:
- 16–32 CPU cores
- 64 GB RAM
- 1–2 TB NVMe (temp workspace)
- 1 Gbps network

Benchmark before committing to specific node counts. Add `FF-N` nodes as needed with no
architecture changes.

---

## 22. GPU roadmap

Do not provision GPUs unless actual transcode volume justifies the cost.

When GPU acceleration is warranted:

```
Redis queues:
  transcode.cpu → CPU worker pool
  transcode.gpu → GPU worker pool
```

Workers declare their capabilities on registration. The job dispatcher routes accordingly.

---

## 23. Cloudflare R2 strategy

R2 is the **durable, long-term media layer**.

Stored in R2:
- Uploaded source assets
- Finished clip exports
- Thumbnails
- Archived recordings (uploaded from NVMe after retention window)

R2 is NOT:
- A live recording target (too high latency for segment writes)
- A hot working directory for FFmpeg jobs

Local NVMe = hot/temporary. R2 = durable/permanent. Never conflate these.

---

## 24. YouTube / Facebook distribution

```
Encoder → MediaMTX → YouTube RTMP
                   → Facebook RTMP
```

MediaMTX handles RTMP re-streaming. The Rust API manages destination credentials
and instructs MediaMTX via its HTTP API when to start/stop forwarding.

Cloudflare is NOT used for live video distribution (no Cloudflare Stream). Cloudflare
provides: frontend hosting, API protection, DNS, WAF, R2, CDN for finished clips.

---

## 25. Multiple simultaneous editors

The architecture supports unlimited concurrent editors.

```
Editor A ─┐
Editor B ─┤
Editor C ─┼──→ Rust API (stateless) → Redis queue → FFmpeg workers
Editor D ─┤
Editor E ─┘
```

Export jobs are asynchronous. Each editor's job enters the Redis queue independently.
Job status is delivered back via WebSocket/SSE. One editor's heavy export does not
block any other editor's request.

---

## 26. Concurrency and optimistic locking

Clip versions use optimistic locking to prevent silent data loss:

```sql
clip_versions (
  id         UUID,
  clip_id    UUID,
  version    INTEGER,  -- incremented on every save
  updated_at TIMESTAMPTZ,
  ...
)
```

On save, the API checks that the client's version matches the current version.
If another editor saved first, the API returns `409 Conflict` and the client must
reload before re-applying their changes.

---

## 27. Media node lifecycle

```
PROVISIONING → ACTIVE → DRAINING → MAINTENANCE → ACTIVE
                                  ↓
                               OFFLINE
```

| State | New streams assigned | Existing streams continue |
|---|---|---|
| PROVISIONING | No | N/A |
| ACTIVE | Yes | Yes |
| DRAINING | No | Yes |
| MAINTENANCE | No | No |
| OFFLINE | No | No |

Set a node to `DRAINING` before maintenance. Wait for `active_streams = 0`. Then maintain.
Existing streams are never forcibly migrated.

---

## 28. FFmpeg worker lifecycle

```
READY → BUSY → DRAINING → OFFLINE
```

| State | New jobs assigned | Running jobs continue |
|---|---|---|
| READY | Yes | N/A |
| BUSY | Yes (up to concurrency limit) | Yes |
| DRAINING | No | Yes |
| OFFLINE | No | No |

Drain workers before maintenance. Running jobs complete. Redis routes new jobs elsewhere.

---

## 29. Horizontal scaling model

Each plane scales independently:

```
Rust API:   +1 / +2 / +N instances  (stateless, behind load balancer)
MediaMTX:   +1 / +2 / +N nodes      (additive, existing streams unaffected)
FFmpeg:     +1 / +2 / +N workers    (additive, Redis distributes new jobs)
```

Adding capacity to one plane does not require changes to any other plane.

---

## 30. Adding a channel — zero disruption

```
MTX-01: channels A–H
MTX-02: channels I–L

Add channel M → Scheduler → MTX-02 (lowest load)
```

Channels A through L are unaffected. No restarts. No migration.

---

## 31. Adding an FFmpeg server — zero disruption

```
Provision FF-02
  → register with control plane
  → health check passes
  → state: READY
  → Redis begins assigning new jobs
```

Jobs running on FF-01 continue unaffected.

---

## 32. Adding an API instance — zero disruption

```
Provision Rust-03
  → starts up (stateless, reads from PostgreSQL + Redis)
  → Cloudflare load balancer adds it to rotation
```

All existing requests continue. No sessions are lost (JWT-based).

---

## 33. What is NOT deployed at MVP

Deliberately excluded to avoid premature complexity:

- Kubernetes
- Kafka or any event streaming platform
- Service mesh (Istio, Linkerd)
- Per-microservice databases
- Multi-region active-active PostgreSQL
- Active-active MediaMTX across regions
- GPU fleet
- Complex event-sourcing

See [ADR-006](../adr/ADR-006-no-kubernetes-mvp.md) for rationale.

---

## 34. Initial infrastructure sizing

| Server | CPU | RAM | Storage | Network |
|---|---|---|---|---|
| MediaMTX-01 | 8–16 cores | 32–64 GB | 2 TB NVMe | 1 Gbps |
| MediaMTX-02 | 8–16 cores | 32–64 GB | 2 TB NVMe | 1 Gbps |
| FFmpeg-01 | 16–32 cores | 64 GB | 1–2 TB NVMe | 1 Gbps |
| Rust API (×2) | 4–8 vCPU | 8–16 GB | 100 GB SSD | 1 Gbps |
| PostgreSQL | Managed | — | — | — |
| Redis | Managed | — | — | — |
| R2 | Cloudflare | — | — | — |

---

## 35. Provider strategy

**Vultr** (all compute):
- MediaMTX nodes: High Performance AMD (vhp series, NVMe, strong network)
- FFmpeg workers: High Performance AMD (vhp series, high vCPU)
- Rust API: Cloud Compute (vc2 series, lightweight VPS)
- Autoscaling: Vultr Cloud API (`POST /v2/instances`, `DELETE /v2/instances/{id}`)

**Cloudflare** (for edge and storage):
- Frontend: Pages
- API protection: WAF
- Media storage: R2
- DNS, CDN

Benchmark actual MediaMTX + FFmpeg workloads before committing to server classes.

---

## 36. Reliability model

| Component | Reliability approach |
|---|---|
| Rust API | Multiple stateless instances behind load balancer |
| PostgreSQL | Managed with automated backups and point-in-time recovery |
| Redis | Managed with persistence and automatic failover |
| MediaMTX | Multiple nodes, health monitoring, draining protocol |
| FFmpeg | Multiple workers, Redis queue with retries, dead-letter handling |
| R2 | Cloudflare's durable object storage (11 nines durability) |

---

## 37. HA future: backup inputs and failover

Node-level scaling ≠ stream-level HA. If `MTX-01` fails, channels on that node are
affected.

Future HA architecture:

```
Primary encoder → MTX-01 (primary)
Backup encoder  → MTX-02 (standby)

Automatic failover: if MTX-01 health check fails, route playback to MTX-02
```

This is a separate HA layer and is out of scope for MVP.

---

## 38. Technology stack reference

| Layer | Technology |
|---|---|
| Frontend | SvelteKit 5 + TypeScript |
| UI framework | Tailwind CSS |
| API | Rust + Axum + Tokio + SQLx |
| Database | **Supabase PostgreSQL** (session-mode port 5432 ONLY) |
| Tenant isolation | Organization ID + PostgreSQL RLS + Rust auth middleware |
| Cache / queue | **Upstash Redis** (TCP `rediss://` — NOT HTTP REST) |
| Auth provider | **Supabase Auth** (RS256 JWT, `aud = "authenticated"`) |
| User sync | **Postgres trigger** `on_auth_user_created` (no HTTP webhook) |
| Live media | MediaMTX (globally distributed node pool) |
| Live storage | Local enterprise NVMe (per media node) |
| Video processing | FFmpeg (region co-located worker pools) |
| Durable media | Cloudflare R2 |
| Frontend / CDN | Cloudflare Pages + CDN |
| Live distribution | MediaMTX → YouTube / Facebook RTMP |
| API communication | REST/JSON + WebSocket + SSE |
| Monitoring | Prometheus-compatible metrics + centralized logs + alerts |
| Geo placement | 5-dimension scoring: slot/cpu/network/disk/geo (ADR-017) |
| Deployment | Dedicated/VPS + Supabase managed PG + Upstash Redis + Cloudflare |
| Orchestration | Rust control plane + Redis queues (no Kubernetes at MVP) |
| Containerization | Docker (OCI containers) |
| Kubernetes | Not at MVP (ADR-006) |

---

## Enterprise Readiness Roadmap

The six enterprise-grade capabilities planned for Phase 5–7 are documented separately:

| Capability | Document |
|-----------|---------|
| Per-tenant noisy-neighbor quotas | [ENTERPRISE-READINESS.md §1](ENTERPRISE-READINESS.md#1-per-tenant-noisy-neighbor-quotas) |
| High-availability topology (RTO/RPO) | [ENTERPRISE-READINESS.md §2](ENTERPRISE-READINESS.md#2-high-availability-topology) |
| KMS envelope encryption for secrets | [ENTERPRISE-READINESS.md §3](ENTERPRISE-READINESS.md#3-secrets-management-and-kms-envelope-encryption) + [ADR-008](../adr/ADR-008-kms-secrets-envelope-encryption.md) |
| SSO (OIDC/SAML 2.0) + SCIM provisioning | [ENTERPRISE-READINESS.md §4](ENTERPRISE-READINESS.md#4-sso-and-scim-identity-federation) + [ADR-007](../adr/ADR-007-sso-scim-identity-federation.md) |
| OpenTelemetry distributed tracing | [ENTERPRISE-READINESS.md §5](ENTERPRISE-READINESS.md#5-distributed-tracing-with-opentelemetry) + [ADR-009](../adr/ADR-009-opentelemetry-distributed-tracing.md) |
| Disaster recovery and compliance (SOC 2) | [ENTERPRISE-READINESS.md §6](ENTERPRISE-READINESS.md#6-disaster-recovery-and-compliance-posture) |

---

## Build phases

This architecture is built in phases. **Do not deploy Phase 4 before Phase 1 is stable.**

| Phase | Goal | Infrastructure | Status |
|---|---|---|---|
| **0** | Core loop proven locally | Docker only | Build first |
| **1** | First production system | 3 servers + Supabase + Upstash + Cloudflare | ~$160/mo |
| **2** | First paying customers | Phase 1 + Stripe billing | ~$160/mo + fees |
| **3** | Scale to demand | +media nodes, +workers as needed | Linear cost |
| **4** | Regional expansion | +servers per region (no code changes) | Linear cost |

**The architecture described in this document is the Phase 4 destination.**  
Phase 1 runs on three servers. The interfaces are identical.

See [MVP_GUIDE.md](MVP_GUIDE.md) for the full phased playbook.

