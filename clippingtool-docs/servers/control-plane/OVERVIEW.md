# Control Plane — Overview

**Role:** Stateless multi-tenant SaaS control layer  
**Repos:** `clippingtool-api`, `clippingtool-web`  
**Managed services:** Supabase PostgreSQL, Upstash Redis, Cloudflare Pages

---

## What the control plane does

The control plane is the **brain** of ClippingTool. It handles all application logic,
user-facing APIs, authentication, authorisation, and orchestration of the media and
processing planes. It never processes video and never holds media files.

### Responsibilities

| Domain | What it owns |
|---|---|
| Identity | Users, sessions, Supabase Auth JWT validation |
| Multi-tenancy | Organizations, memberships, RBAC (Owner/Admin/Editor/Publisher) |
| Streams | Stream lifecycle, credential generation, media node assignment |
| Assets | Upload URL generation, asset metadata, soft-delete |
| Clips | Clip creation (5 modes), segment resolution, job dispatch |
| Destinations | YouTube/Facebook RTMP credentials (encrypted at rest) |
| Publishing | Publishing job lifecycle |
| Jobs | Processing job tracking, status SSE |
| Notifications | Real-time SSE notification stream |
| Media nodes | Node registration, heartbeat, health monitoring, lifecycle state |
| Orchestration | Stream placement scheduling, reconciliation loop |
| Audit | Audit log (Phase 2) |
| Billing | Future |

### What it does NOT do

- ❌ Accept RTMP streams (media plane)
- ❌ Run FFmpeg (processing plane)
- ❌ Store video files (R2 / NVMe)
- ❌ Expose PostgreSQL or Redis to browser

---

## Components

```
Browser (SvelteKit on Cloudflare Pages)
         │
         │ HTTPS / WebSocket / SSE
         │
         ▼
    Rust / Axum API ──── Supabase PostgreSQL (port 5432, RLS)
         │
         ├─── Upstash Redis (TCP rediss://, BLPOP)
         │
         └─── Cloudflare R2 (presigned URL generation only)
```

### Rust/Axum API

- Stateless — all state lives in PostgreSQL or Redis
- Multiple instances can run simultaneously behind a load balancer
- JWT validation is done locally against Supabase Auth JWKS (zero network on hot path)
- `SQLX_OFFLINE=true` + `.sqlx/` cache required for builds without a live DB

### SvelteKit frontend

- Deployed to Cloudflare Pages
- TypeScript + Tailwind CSS
- Communicates exclusively via HTTPS/WSS/SSE to the Rust API
- Never has direct access to PostgreSQL, Redis, or FFmpeg

### PostgreSQL

- **Managed:** Supabase (or self-hosted for dev)
- **Port 5432 ONLY** — do not use 6543 (Supabase transaction pooler silently breaks RLS)
- Row-Level Security (RLS) on all tenant tables
- Two connection roles:
  - `clippingtool_app` — runtime queries, subject to RLS
  - `clippingtool` / `postgres` — migrations and auth bootstrap only

### Redis

- **Managed:** Upstash Redis
- **TCP only (`rediss://`)** — HTTP REST does not support BLPOP
- Used for: job queues, event pub/sub, rate limiting, cache

---

## Data flow: clip export request

```
Editor browser
     │
     │ POST /v1/clips/:id/export
     ▼
Rust API
     │
     ├── Validate JWT (Supabase Auth, RS256)
     ├── Check organization membership (PostgreSQL)
     ├── Check clip ownership + RLS (PostgreSQL)
     ├── Insert processing_job row (PostgreSQL)
     │
     ├── RPUSH job envelope to Redis queue (clip-copy or clip-transcode)
     │
     └── Return 202 Accepted + job_id
          │
          (async)
          │
     FFmpeg worker picks up from Redis
          │
          ▼
     Process → R2 → callback to API
          │
          ▼
     API updates job status
          │
          ▼
     SSE → browser ("job completed")
```

---

## Security model

| Layer | What it enforces |
|---|---|
| Cloudflare WAF | DDoS, bot protection, TLS termination |
| `AUTH_MIDDLEWARE` | Validates Supabase RS256 JWT on every request |
| `service_role` rejection | Any JWT with `role: service_role` is rejected with HTTP 403 |
| Rust RBAC | Role check before every mutation (Owner ≥ Admin ≥ Editor ≥ Publisher) |
| PostgreSQL RLS | `organization_id` enforced at DB level — second line of defence |
| R2 signed URLs | 15-minute TTL, server-generated only, never permanent credentials |

---

## Multi-tenancy

Every tenant-owned object carries `organization_id`:

```sql
clips
----------------
id                UUID PRIMARY KEY
organization_id   UUID NOT NULL  -- tenant boundary
source_asset_id   UUID
created_by        UUID
status            TEXT
...
```

Object namespace in R2:

```
org/<organization-id>/
    assets/
    recordings/
    clips/
    thumbnails/
```

A user from org A **cannot** access org B's objects at any layer:
1. Rust auth middleware checks JWT + membership
2. PostgreSQL RLS enforces `organization_id` filter
3. R2 presigned URLs are scoped to org namespace
