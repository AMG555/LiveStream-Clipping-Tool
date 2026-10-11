# Interfaces — clippingtool-api

This document is the authoritative cross-service contract for `clippingtool-api`.
Every service that interacts with this service should reference this document.

---

## Exposes

### HTTP API

- **Port:** `8080`
- **Protocol:** HTTP/1.1, HTTP/2 (via Cloudflare proxy)
- **Auth:** Bearer JWT in `Authorization` header
- **Full spec:** [`clippingtool-docs/api/openapi.yaml`](../clippingtool-docs/api/openapi.yaml)

Key route groups:
```
POST   /v1/auth/login
POST   /v1/auth/logout
GET    /v1/auth/me

GET    /v1/organizations
POST   /v1/organizations
GET    /v1/organizations/{org_id}
PATCH  /v1/organizations/{org_id}

GET    /v1/organizations/{org_id}/streams
POST   /v1/organizations/{org_id}/streams
GET    /v1/organizations/{org_id}/streams/{stream_id}

POST   /v1/organizations/{org_id}/clips
GET    /v1/organizations/{org_id}/clips/{clip_id}
POST   /v1/organizations/{org_id}/clips/{clip_id}/export

GET    /v1/organizations/{org_id}/jobs/{job_id}

GET    /v1/organizations/{org_id}/destinations
POST   /v1/organizations/{org_id}/destinations

GET    /health
```

### WebSocket

- **Endpoint:** `ws://host:8080/ws`
- **Auth:** JWT passed as query param `?token=` on connection
- Events pushed to connected clients: job status updates, stream health changes, notifications

### SSE (Server-Sent Events)

- **Endpoint:** `GET /v1/organizations/{org_id}/events`
- **Auth:** Bearer JWT
- Events: same as WebSocket

---

## Depends on

### PostgreSQL

- **Variable:** `DATABASE_URL`
- **Access:** Read/write to all tables
- **Migrations:** Managed via SQLx (`migrations/` directory)
- **Isolation:** Sets `app.organization_id` session variable for RLS

### Redis

- **Variable:** `REDIS_URL`
- **Writes to queues:**
  - `clip-copy` — `ClipCopyJob` JSON (see `clippingtool-types`)
  - `clip-transcode` — `ClipTranscodeJob` JSON
  - `thumbnail` — `ThumbnailJob` JSON
  - `media-processing` — `MediaProcessingJob` JSON
  - `publishing` — `PublishingJob` JSON

### MediaMTX HTTP API

- **Variable:** `MEDIAMTX_API_BASE_URL` (internal network URL, e.g. `http://10.0.0.10:9997`)
- **Variable:** `MEDIAMTX_API_TOKEN`
- **Calls made:**
  - `GET /v3/paths/list` — list active stream paths
  - `POST /v3/config/paths/add/{name}` — add a stream path
  - `DELETE /v3/config/paths/delete/{name}` — remove a stream path
  - `GET /v3/paths/get/{name}` — get stream path status

### Cloudflare R2

- **Variables:** `R2_ACCOUNT_ID`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`, `R2_BUCKET_NAME`
- **Operations:** Presigned URL generation only (no direct object writes from the API)
- **Endpoint:** `https://{R2_ACCOUNT_ID}.r2.cloudflarestorage.com`

---

## R2 paths generated (for presigned URLs)

```
org/{organization_id}/assets/{asset_id}/{filename}          — asset upload URLs
org/{organization_id}/clips/{clip_id}/v{version}/output.mp4 — clip download URLs
org/{organization_id}/thumbnails/{asset_id}/{size}.jpg       — thumbnail download URLs
org/{organization_id}/recordings/{recording_id}/{index}.ts   — segment download URLs
```

---

## Worker callback (inbound)

Workers call back to the API when a job completes:

```
POST /v1/internal/jobs/{job_id}/complete
POST /v1/internal/jobs/{job_id}/fail
```

These endpoints are internal-only (not exposed via Cloudflare WAF; restricted by IP).

---

## Media node callbacks (inbound)

Media nodes report heartbeats and stream events:

```
POST /v1/internal/media-nodes/{node_id}/heartbeat
POST /v1/internal/media-nodes/{node_id}/stream-started
POST /v1/internal/media-nodes/{node_id}/stream-stopped
```

These endpoints are internal-only, authenticated with `NODE_API_TOKEN`.
