# Storage Layer — Operations

---

## R2 health checks

### Verify R2 connectivity

```bash
# From any API or worker server
AWS_ACCESS_KEY_ID=$R2_ACCESS_KEY_ID \
AWS_SECRET_ACCESS_KEY=$R2_SECRET_ACCESS_KEY \
aws s3 ls s3://$R2_BUCKET_NAME/ \
  --endpoint-url https://$R2_ACCOUNT_ID.r2.cloudflarestorage.com \
  --max-items 5
```

### Verify presigned URL generation (via API)

```bash
curl -s -X POST https://api.clippingtool.com/v1/assets/upload-url \
  -H "Authorization: Bearer <valid-jwt>" \
  -H "Content-Type: application/json" \
  -d '{"filename":"health-check.mp4","content_type":"video/mp4","size_bytes":1}' \
  | jq '.upload_url'
```

---

## R2 API token rotation

1. In Cloudflare Dashboard → R2 → Manage R2 API Tokens
2. Create a new token with the same permissions (Object Read & Write)
3. Update `R2_ACCESS_KEY_ID` and `R2_SECRET_ACCESS_KEY` in:
   - All API server `.env` / systemd `EnvironmentFile`
   - All FFmpeg worker `.env` / systemd `EnvironmentFile`
4. Rolling restart of API and worker instances
5. Delete old token in Cloudflare dashboard

The token rotation window (old and new token both valid) depends on
Cloudflare's implementation — rotate quickly to minimise exposure.

---

## NVMe monitoring

### Disk usage

```bash
# On each media node
df -h /mnt/nvme

# Per-stream disk usage (shows which streams are using the most space)
du -sh /mnt/nvme/recordings/*/

# Total recording file count
find /mnt/nvme/recordings -name "*.ts" | wc -l
```

### Alert thresholds

| NVMe usage | Action |
|---|---|
| > 70% | Warning — check archiver job is running |
| > 85% | Critical — manually trigger archiver or temporarily reduce DVR window |
| > 95% | Emergency — MediaMTX may stop recording; run emergency cleanup |

### Verify archiver is running

```bash
# The archiver is a background task in the API — check logs
journalctl -u clippingtool-api | grep "archiver"

# Check recording_segments table for stuck 'local' segments
psql $DATABASE_URL -c "
  SELECT COUNT(*), MIN(end_time), MAX(end_time)
  FROM recording_segments
  WHERE status = 'local'
    AND end_time < NOW() - INTERVAL '72 hours'
"
# If count > 0 and growing: archiver is not running or failing
```

---

## Manual archival (emergency)

If the archiver job falls behind and NVMe disk is filling:

```bash
# List segments ready to archive (older than 48 hours, still 'local')
psql $DATABASE_URL -c "
  SELECT id, stream_id, storage_path, size
  FROM recording_segments
  WHERE status = 'local'
    AND end_time < NOW() - INTERVAL '48 hours'
  ORDER BY end_time
  LIMIT 100
"

# Use the archive script (clippingtool-infra/scripts/archive-segments.sh)
# This script:
# 1. Reads segment metadata from DB
# 2. Uploads .ts file to R2
# 3. Updates recording_segments.status = 'archived'
# 4. Deletes local .ts file

# Run in dry-run first:
./scripts/archive-segments.sh --dry-run --older-than 48h

# Then for real:
./scripts/archive-segments.sh --older-than 48h
```

---

## Recovering from R2 outage

Cloudflare R2 has high availability (99.9%+ SLA). In the unlikely event of
an R2 outage:

**During outage:**
- Live streaming continues (media plane is unaffected)
- DVR recording to NVMe continues
- Clip export jobs will fail (can't upload to R2) — they will retry
- Browser uploads will fail
- Clip downloads will fail

**Recovery:**
- Failed export jobs will retry automatically after R2 returns
- Check Redis dead-letter queue for jobs that exhausted retries before R2 recovered
- Re-queue dead-letter jobs if needed (see processing/OPERATIONS.md)

---

## Storage cost monitoring

```bash
# R2 storage usage via Cloudflare API
curl "https://api.cloudflare.com/client/v4/accounts/$CF_ACCOUNT_ID/r2/buckets/$R2_BUCKET_NAME/usage" \
  -H "Authorization: Bearer $CF_API_TOKEN" | jq '.result.object_count, .result.payload_size'

# Per-organization storage usage (in PostgreSQL)
psql $DATABASE_URL -c "
  SELECT
    o.name AS org_name,
    COUNT(a.id) AS asset_count,
    SUM(a.size_bytes) / (1024*1024*1024.0) AS total_gb
  FROM assets a
  JOIN organizations o ON o.id = a.organization_id
  WHERE a.deleted_at IS NULL
  GROUP BY o.id, o.name
  ORDER BY total_gb DESC
"
```

---

## Data deletion compliance (DPDP / GDPR)

When a user requests erasure:
1. Rust API marks all user assets as `deleted_at = NOW()` (soft delete)
2. A scheduled job (Phase 2) hard-deletes the R2 objects and DB rows
3. Recording segments are handled separately (may affect other users' clips — review)

For immediate hard deletion (e.g. legal requirement):
```bash
# Delete all R2 objects for an organization
aws s3 rm s3://$R2_BUCKET_NAME/org/<org-id>/ \
  --recursive \
  --endpoint-url https://$R2_ACCOUNT_ID.r2.cloudflarestorage.com

# Then delete DB records
psql $DATABASE_URL -c "
  DELETE FROM assets WHERE organization_id = '<org-id>';
  DELETE FROM clips WHERE organization_id = '<org-id>';
  -- ... other tables
"
```

Follow `clippingtool-docs/compliance/DPDP_PROGRESS.md` for the full
data erasure process.
