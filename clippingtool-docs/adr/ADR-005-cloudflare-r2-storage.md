# ADR-005: Cloudflare R2 for durable media storage

**Date:** 2025-01-15
**Status:** Accepted

---

## Context

The platform produces and stores large volumes of media objects:

- Uploaded source assets (video files)
- Finished clip exports (MP4)
- Thumbnails (JPEG/WebP)
- Archived DVR recordings (TS segments, after local NVMe retention expires)

These objects must be:
- Durably stored (not lost if a server fails)
- Accessible to FFmpeg workers for processing (read) and output upload (write)
- Accessible to end users for download (via time-limited signed URLs)
- Organized by tenant (organization isolation)
- Cost-effective at the expected volume (hundreds of TB/month at scale)

---

## Decision

Use **Cloudflare R2** as the primary durable object storage layer.

R2 is accessed via the S3-compatible API. Rust workers use the `aws-sdk-s3` crate pointed at
the R2 endpoint. The Rust API generates time-limited presigned URLs for user-facing downloads.

Object namespace:
```
org/{organization_id}/assets/{asset_id}/{filename}
org/{organization_id}/clips/{clip_id}/v{version}/output.mp4
org/{organization_id}/thumbnails/{asset_id}/{size}.jpg
org/{organization_id}/recordings/{recording_id}/{segment_index}.ts
```

---

## Consequences

**What becomes easier:**
- No egress fees when serving objects via Cloudflare CDN (R2's primary cost advantage over S3)
- S3-compatible API means standard tooling (aws-sdk-s3, rclone, s3cmd) works without modification
- Already using Cloudflare for frontend, DNS, and WAF — unified billing and support
- R2's durability (11 nines) meets enterprise storage requirements without additional replication
- Presigned URL pattern keeps bucket credentials off client devices (security requirement)

**What becomes harder:**
- R2 does not support S3 Object Lambda or advanced lifecycle triggers (use control plane cron instead)
- R2 event notifications are less mature than S3 EventBridge (use polling or webhooks instead)
- Migrating away from R2 to another provider requires updating all storage_path values in the DB

**Operational notes:**
- Local NVMe on media nodes is NOT R2. NVMe = hot/temporary. R2 = durable/permanent.
- Segment archival from NVMe to R2 is handled by a systemd timer on each media node
- FFmpeg workers never write to NVMe directly; they write to R2 after completing a job
- The Rust API never exposes permanent R2 credentials; only presigned URLs with expiry

---

## Alternatives considered

### AWS S3

**Pros:** Market standard, vast ecosystem, mature event triggers, S3 Select

**Cons:**
- Egress fees at scale: $0.09/GB egress from S3 vs $0.00/GB egress from R2 via Cloudflare
  At 100 TB/month of clip downloads: S3 egress ≈ $9,000/month vs R2 ≈ $0/month via CDN
- More complex IAM for cross-service access
- Already using Cloudflare for edge — introducing AWS for storage adds a second cloud vendor

**Rejected because:** Egress cost is the dominant storage cost driver for a media platform.
R2's zero-egress-fee model is a structural cost advantage that cannot be ignored at scale.

### Self-hosted MinIO on dedicated servers

**Pros:** Full control, no per-GB storage cost, runs on existing hardware

**Cons:**
- Requires dedicated servers (capital cost) or additional VPS (operational cost)
- Replication and durability must be self-managed (operationally complex)
- On-call responsibility for storage failures
- No CDN integration without additional reverse proxy setup

**Rejected because:** Managing storage durability is not a core competency. Managed object
storage is significantly cheaper when including operational cost at this scale.

### Backblaze B2

**Pros:** Very low storage cost, S3-compatible API

**Cons:**
- Egress fees unless paired with a CDN (Cloudflare partnership provides free egress, but
  adds complexity compared to native R2 + Cloudflare CDN integration)
- Less geographic redundancy than R2 (single-region by default)

**Rejected because:** The R2 + Cloudflare stack provides a simpler integrated solution
with equivalent or better cost at scale.
