# Storage Layer — Capacity Planning

**Services covered:** Cloudflare R2 (DVR bucket + clips bucket) and NVMe hot tier on media nodes.  
**Product context:** 24/7 news channels. Channels never stop. Storage is provisioned ahead of need.

> All cost figures use R2 pricing at time of writing ($0.015 / GB-month storage, $4.50 / million Class A writes, $0.36 / million Class B reads, $0 egress). **[VERIFY current R2 pricing before budgeting.]** Inbound to R2 is free.

---

## 1. Two-bucket model

| Bucket | Contents | Lifecycle rule | Notes |
|---|---|---|---|
| `clippingtool-dvr` | Rolling segments from every channel | ~3 days (always longer than the longest tenant `dvr_window_hours`) | Sweeper enforces the exact tenant window; lifecycle is safety net only (R2 deletion is not exact) |
| `clippingtool-media` | Clips, exports, thumbnails, uploaded assets | None — clips are permanent | Never apply a lifecycle rule to this bucket |

**Rule:** never add a lifecycle rule to `clippingtool-media`. See T34 in `security/THREAT-MODEL.md`.

---

## 2. DVR bucket sizing

### Storage formula

```
dvr_rolling_GB = bitrate_Mbps × 0.45 × dvr_window_hours
```

`bitrate_Mbps × 0.45` converts to GB/hour (1 Mbps continuous = 0.45 GB/hour).  
`dvr_window_hours` is the per-tenant setting (default 48).

| Bitrate | 24h window | 48h default | 7-day | 30-day |
|---|---|---|---|---|
| 4 Mbps | ~43 GB | ~86 GB | ~302 GB | ~1,296 GB |
| 6 Mbps | ~65 GB | ~130 GB | ~454 GB | ~1,944 GB |
| 10 Mbps | ~108 GB | ~216 GB | ~756 GB | ~3,240 GB |

These figures are per channel. Two channels at 6 Mbps with the 48h default ≈ **260 GB** in the DVR bucket.

### DVR storage cost estimate (per channel, R2)

| Bitrate | 24h window | 48h default | 7-day | 30-day |
|---|---|---|---|---|
| 4 Mbps | ~$0.65/mo | ~$1.30/mo | ~$4.50/mo | ~$19.40/mo |
| 6 Mbps | ~$0.98/mo | ~$1.95/mo | ~$6.80/mo | ~$29.20/mo |
| 10 Mbps | ~$1.62/mo | ~$3.25/mo | ~$11.30/mo | ~$48.60/mo |

Rolling window means storage is roughly constant (new segments arrive; old ones are deleted by the sweeper). Cost above is the steady-state monthly charge.

### R2 write operations (DVR segments)

Every completed segment is one Class A write. Segment length drives cost:

| Segment length | Writes/day (1 channel, 24/7) | Monthly writes | Monthly cost (Class A) |
|---|---|---|---|
| 2 s | 43,200 | ~1.30 M | ~$5.85 |
| 4 s | 21,600 | ~0.65 M | ~$2.92 |
| 6 s | 14,400 | ~0.43 M | ~$1.95 |
| 10 s | 8,640 | ~0.26 M | ~$1.17 |

Pilot (2 channels at 4 s segments): ~$5.84/month in writes. **[VERIFY]** segment length against load test results — shorter segments reduce clip-wait time but increase cost.

---

## 3. Clips bucket sizing

Clips are permanent; the bucket grows without bound until clips are explicitly deleted.

### Clip size estimate

```
clip_size_MB = bitrate_Mbps × duration_seconds × 0.125      (Mbps × 0.125 = MB/s)
```

| Bitrate | 15 s clip | 60 s clip | 5 min clip | 15 min clip |
|---|---|---|---|---|
| 4 Mbps | ~7.5 MB | ~30 MB | ~150 MB | ~450 MB |
| 6 Mbps | ~11 MB | ~45 MB | ~225 MB | ~675 MB |
| 10 Mbps | ~19 MB | ~75 MB | ~375 MB | ~1,125 MB |

Reframed / re-encoded clips (9:16, watermark) are similar size to stream-copy clips at the target output bitrate. Captions add negligible bytes.

### Clips bucket cost

At $0.015/GB-month:

| Total clips stored | Monthly cost |
|---|---|
| 10 GB | $0.15 |
| 100 GB | $1.50 |
| 1 TB | $15.00 |
| 10 TB | $150.00 |

No lifecycle rule on clips. Cost grows with customer usage. Track per-org clip storage via `SUM(clips.size_bytes)` per `organization_id` for billing (BILL-07).

---

## 4. NVMe hot-tier sizing (on media nodes)

The newest 12h of every channel's DVR is kept on the media node's local NVMe. This is covered in detail in [`media-node/CAPACITY.md`](../media-node/CAPACITY.md). Summary:

| Bitrate | Local 12h footprint | Headroom on 180 GB NVMe (after ~15 GB OS) |
|---|---|---|
| 4 Mbps | ~22 GB | ✅ Fits; room for a second 4 Mbps channel |
| 6 Mbps | ~32 GB | ✅ Fits; 130 GB free |
| 10 Mbps | ~54 GB | ✅ Fits; but no room to add a second 10 Mbps channel |

---

## 5. Pilot total storage cost estimate (2 channels, 6 Mbps, 48h DVR, 4 s segments)

| Item | Monthly estimate |
|---|---|
| DVR bucket storage (2 × ~$1.95) | ~$3.90 |
| DVR writes (2 × ~$2.92) | ~$5.84 |
| Clips bucket (grows; assume 50 GB at start) | ~$0.75 |
| R2 reads for clipping (negligible at pilot scale) | < $0.10 |
| **Total R2 (estimate)** | **~$10–12/month** |

R2 egress is $0. No CDN egress cost for clip delivery or DVR reads.

---

## 6. Scaling guidance

### DVR bucket scales linearly with channels × bitrate × window
Adding a channel at 6 Mbps / 48h window adds ~$1.95/month in storage plus ~$2.92/month in writes.

### Clips bucket scales with clip volume and retention
- Default: clips permanent. Inform tenants via billing dashboard (BILL-02).
- Growth plan: tenant-level clip retention policy (e.g. auto-delete clips older than 90 days) as a paid option, not a cost-cutting default.

### Segment length is the main write-cost lever
Going from 4 s to 10 s segments halves write cost and reduces "clip last N seconds" wait by up to 6 s. Confirm the trade-off from the load test before changing the default. See `LOAD_TEST_PLAN.md` section 3.

### Window changes
- **Shortening** `dvr_window_hours`: sweeper deletes the extra footage immediately. Inform tenants clearly before the change (EDGE-15).
- **Lengthening**: does not restore deleted footage. New footage accumulates at the new window going forward.

---

## 7. R2 operational limits

| Limit | Value | Notes |
|---|---|---|
| Single object size | 5 TB (multipart) / 5 GB (single PUT) | Segments are seconds-long; single PUT is fine |
| Bucket key count | No documented limit | One bucket for all tenants is fine; org-prefixed keys |
| Lifecycle rule precision | ~24 h lag after expiry | Never rely on lifecycle for exact deletion; use the sweeper |
| R2 availability SLA | 99.9%+ | Live streaming unaffected during R2 outage; see `OPERATIONS.md` |

---

## 8. Alerts

| Metric | Threshold | Action |
|---|---|---|
| DVR bucket objects older than `dvr_window_hours + 24h` | Any | Sweeper is stuck; investigate and re-run |
| Clips bucket total size growth rate | > 2× expected | Investigate abnormal usage; check per-org breakdown |
| R2 upload lag (segment finish → `uploaded_at`) | p95 > 60 s | Node or uplink issue; see `media-node/OPERATIONS.md` |
| R2 upload failures (consecutive) | ≥ 3 per segment | Alert; local copy protected by EDGE-09 guard until resolved |
| R2 write operation cost (monthly projection) | > 2× estimate | Segment length or channel count increased unexpectedly |

---

## 9. Open questions (resolve before scaling)

| # | Question | Impact |
|---|---|---|
| 1 | Actual segment length from load test | Write cost, clip-wait time, all estimates above |
| 2 | Current R2 pricing (verify before billing customers) | All cost estimates |
| 3 | Does Vultr count inbound traffic toward the 6 TB allowance? | Node bandwidth math, not R2 cost |
| 4 | Tenant DVR window distribution (what % will use 7d or 30d plans)? | DVR bucket total size projection |

See also open questions in [`media-node/CAPACITY.md`](../media-node/CAPACITY.md) and `LOAD_TEST_PLAN.md` section 9.
