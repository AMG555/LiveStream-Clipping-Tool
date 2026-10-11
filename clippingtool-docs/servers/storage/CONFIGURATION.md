# Storage Layer — Configuration Reference

---

## R2 environment variables

Set in `clippingtool-api/.env` and `clippingtool-worker/.env`:

| Variable | Required | Description |
|---|---|---|
| `R2_ACCOUNT_ID` | ✅ | Cloudflare account ID (visible in dashboard URL) |
| `R2_ACCESS_KEY_ID` | ✅ | R2 API token access key ID |
| `R2_SECRET_ACCESS_KEY` | ✅ | R2 API token secret access key |
| `R2_BUCKET_NAME` | ✅ | R2 bucket name (e.g. `clippingtool-media`) |

### Endpoint URL (internal)

The API constructs the R2 S3-compatible endpoint automatically:
```
https://<R2_ACCOUNT_ID>.r2.cloudflarestorage.com
```

This is used as the `endpoint_url` for the AWS S3 SDK.

---

## Object key conventions

All R2 keys follow this namespace pattern:

```
org/<organization-id>/<type>/<id>/<filename>
```

Examples:

| Type | Key pattern | Example |
|---|---|---|
| Uploaded asset | `org/<org-id>/assets/<asset-id>/source.<ext>` | `org/abc/assets/123/source.mp4` |
| Archived segment | `org/<org-id>/recordings/<stream-id>/<timestamp>.ts` | `org/abc/recordings/456/2025-01-01T11-15-00.ts` |
| Clip output | `org/<org-id>/clips/<clip-id>/output.mp4` | `org/abc/clips/789/output.mp4` |
| Thumbnail | `org/<org-id>/thumbnails/<clip-id>/<frame>.jpg` | `org/abc/thumbnails/789/thumb.jpg` |
| Export | `org/<org-id>/exports/<job-id>/export.mp4` | `org/abc/exports/999/export.mp4` |

---

## Presigned URL configuration

Presigned URL TTL is hardcoded in the API at 15 minutes.
To change, update `PRESIGNED_URL_TTL_SECS` in `clippingtool-api/src/assets/handlers.rs`.

```rust
const PRESIGNED_URL_TTL_SECS: u32 = 900; // 15 minutes
```

---

## CORS configuration

The bucket requires CORS to allow browser direct uploads.
See [DEPLOYMENT.md](DEPLOYMENT.md#3-set-cors-policy-on-the-bucket) for the CORS rule.

Required headers for browser upload:
- `PUT` method allowed from frontend origin
- `Content-Type` header allowed
- `ETag` header exposed (used for multipart upload verification)

---

## CDN / Cache-Control

When workers upload processed clips to R2, set appropriate Cache-Control headers:

| Object type | Cache-Control | Reasoning |
|---|---|---|
| Clips (published) | `public, max-age=31536000, immutable` | Never changes once created |
| Thumbnails | `public, max-age=86400` | Stable, may be regenerated |
| Segments (archived) | `private, max-age=0` | Access-controlled |
| Uploads (pending) | `private, max-age=0` | Processing in progress |

---

## NVMe configuration

See [../media-node/CONFIGURATION.md](../media-node/CONFIGURATION.md) for
full MediaMTX recording configuration.

Key NVMe settings that affect storage:

```yaml
# mediamtx.yml
recordSegmentDuration: 60s   # 1-minute segments (optimal for clip extraction)
recordDeleteAfter: 0s        # Never auto-delete — archiver job manages this
```

The archiver job (background task) moves segments from NVMe to R2 when:
1. The segment's `end_time` is older than the DVR window (e.g. 48 hours)
2. The segment status is `local` (not yet archived)

After archival:
- `recording_segments.status` → `archived`
- `recording_segments.storage_path` → R2 key
- Local NVMe file is deleted

---

## Storage cost estimate

At $0.015/GB/month (R2 storage rate):

| Monthly storage | Monthly R2 cost |
|---|---|
| 1 TB | ~$15 |
| 5 TB | ~$75 |
| 10 TB | ~$150 |
| 50 TB | ~$750 |

R2 has zero egress fees for data served via Cloudflare CDN.
For direct R2 downloads (not CDN): $0.09/GB (same as AWS S3).
Use Cloudflare CDN for all public clip delivery to avoid egress costs.
