# ClippingTool — Component Responsibilities

This document defines the exact responsibilities and boundaries of each component.
Use this as the authoritative reference when deciding where new code belongs.

---

## Control plane (`clippingtool-api`)

### Owns
- All business logic
- All database writes
- Job enqueueing (writes to Redis queues)
- MediaMTX node orchestration (via MediaMTX HTTP API)
- Authentication and authorization for every request
- WebSocket / SSE event fanout to connected clients
- Rate limiting and abuse prevention

### Does NOT own
- Video processing (no FFmpeg calls)
- Segment file management on NVMe
- Direct database writes from FFmpeg workers or media nodes
- R2 object management (delegates to workers for upload, signs URLs for download)

### Interfaces
- Exposes: REST/JSON on `:8080`, WebSocket on `:8080/ws`, SSE on `:8080/events`
- Reads/writes: PostgreSQL
- Writes to: Redis queues (`clip-copy`, `clip-transcode`, `thumbnail`, `media-processing`, `publishing`)
- Calls: MediaMTX HTTP API on `:9997` (internal network only)
- Writes: R2 signed URL generation (credentials never leave the API)

---

## Frontend (`clippingtool-web`)

### Owns
- All user-facing UI
- Client-side session management (JWT in httpOnly cookie)
- WebSocket / SSE connection to Rust API
- HLS player (points to MediaMTX HLS endpoint via CDN)

### Does NOT own
- Any business logic
- Direct database or Redis access
- Direct MediaMTX API calls
- R2 credential management

### Interfaces
- Calls: Rust API over HTTPS
- Connects: WebSocket/SSE to Rust API
- Plays: HLS from MediaMTX (via Cloudflare CDN for finished clips, direct for live)

---

## Media plane (`clippingtool-media-node`)

### Owns
- RTMP ingest (port 1935)
- HLS ingest and playback (port 8888)
- Stream routing and RTMP forwarding
- DVR segment writing to local NVMe
- Segment sync to R2 (background, after retention window)
- Node health metrics (CPU, RAM, disk, active streams, aggregate bitrate)
- Node registration and heartbeat to control plane

### Does NOT own
- Business logic
- PostgreSQL writes (reports metrics to API; API writes to DB)
- FFmpeg transcoding
- Job queue management

### Interfaces
- Exposes: RTMP `:1935`, HLS `:8888`, MediaMTX API `:9997` (internal only)
- Writes: NVMe at configured `NVME_MOUNT_PATH`
- Writes: R2 (via rclone/s3cmd for archived segments)
- Calls: Control plane API for registration and heartbeat

---

## Processing plane (`clippingtool-worker`)

### Owns
- Job consumption from Redis queues
- FFmpeg command execution for all job types
- Temp workspace management on local NVMe
- R2 upload of finished outputs
- Job status reporting back to control plane API
- Worker registration and heartbeat

### Does NOT own
- Job creation or scheduling (control plane does this)
- PostgreSQL writes (reports completion to API; API writes to DB)
- RTMP ingest or forwarding
- User authentication

### Interfaces
- Consumes: Redis queues (`clip-copy`, `clip-transcode`, `thumbnail`, `media-processing`, `publishing`)
- Reads: NVMe segments (or fetches from R2 if segment is archived)
- Writes: R2 at `org/{organization_id}/{type}/{id}/`
- Calls: Control plane API to report job completion and heartbeat
- Spawns: FFmpeg child processes

---

## Shared types (`clippingtool-types`)

### Owns
- All Rust structs shared between `clippingtool-api` and `clippingtool-worker`
- Job message schemas (serialized into Redis, deserialized by workers)
- Shared API response envelope types
- Domain ID newtypes
- Shared error code enum

### Does NOT own
- Business logic
- I/O (no database, Redis, or HTTP code)
- Configuration

---

## Infrastructure (`clippingtool-infra`)

### Owns
- Local development Docker Compose stack
- Terraform modules for all server types (Vultr)
- Server provisioning scripts
- Makefile developer interface

### Does NOT own
- Application code
- Secrets (uses `.env.example` templates only)

---

## Documentation (`clippingtool-docs`)

### Owns
- Architecture decisions (ADRs)
- Operational runbooks
- OpenAPI contract (source of truth for API shape)
- ERD (source of truth for database schema)
- Security threat model

### Kept in sync with
- `clippingtool-api` route changes → update `api/openapi.yaml`
- SQL migrations → update `architecture/ERD.md`
- New architectural decisions → add ADR
- New operational procedures → add runbook

---

## Decision boundary: where does new code go?

| New requirement | Goes in |
|---|---|
| New REST endpoint | `clippingtool-api` |
| New UI page or component | `clippingtool-web` |
| New Redis job type | `clippingtool-types` (struct) + `clippingtool-api` (enqueue) + `clippingtool-worker` (handler) |
| New FFmpeg filter or operation | `clippingtool-worker` |
| New MediaMTX config option | `clippingtool-media-node` |
| New Terraform resource | `clippingtool-infra` |
| New database table | `clippingtool-api` (migration) + `clippingtool-docs` (ERD update) |
| New architectural decision | `clippingtool-docs` (ADR) |
| New operational procedure | `clippingtool-docs` (runbook) |
