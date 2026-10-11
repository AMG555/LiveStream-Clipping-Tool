# Media Node — Capacity Planning

---

## MVP starting point (Vultr Mumbai)

For 2 concurrent streams with 12-hour local NVMe DVR and up to 48-hour total archival in Cloudflare R2:

```
Vultr High Performance AMD — Mumbai (vc2-4c-8gb)
─────────────────────────────────────────────────
CPU:       4 vCPU
RAM:       8 GB
Storage:   160 GB NVMe (local hot DVR rolling buffer)
Network:   5 TB bandwidth / 1 Gbps
Region:    Mumbai
OS:        Ubuntu 24.04 LTS
Cost:      ~$48/month
```

This is your day-one media node for the 2-channel pilot.

### Tiered DVR storage math (12h local NVMe + 48h Cloudflare R2)

Assuming **~6 Mbps average broadcast bitrate per stream**:

| Streams | 12h local NVMe storage | Fits on 160 GB? | Headroom for OS & buffers | 12h–48h Warm Tier (Cloudflare R2) |
|---|---|---|---|---|
| 1 stream | ~32.5 GB | ✅ Fits | ~127.5 GB free | Synced to R2 ($0 egress) |
| **2 streams (Pilot)** | **~65 GB** | **✅ Fits perfectly** | **~95 GB free (40% disk usage)** | **Synced to R2 ($0 egress)** |
| 3 streams | ~97.5 GB | ✅ Fits | ~62.5 GB free | Synced to R2 ($0 egress) |

**Recommended pilot policy: Tiered 12-hour local NVMe + 48-hour R2 DVR.**

- **0h – 12h (Local NVMe Hot Tier):** 2 streams at 6 Mbps use ~65 GB on local NVMe, leaving ~95 GB (60% disk headroom) for Ubuntu OS, MediaMTX buffers, and logs. Fast cuts (<12h) execute instant stream copy (`-c copy`) in 5 seconds.
- **12h – 48h (Cloudflare R2 Warm Tier):** Older segments continuously shipped to Cloudflare R2 via autonomous `clippingtool-media-agent` outbox uploader and purged locally via 5-tier disk guard (`DVR_RETENTION_HOURS=12`). Workers fetch segments via node VPC read path (or R2 fallback) with **$0 egress fees**.
- **Customer Experience:** Full **48 hours** of DVR clipping history available at all times.

### DVR policy tiers (product architecture)

```
Live clipping:  Available while stream is active (instant)
Hot DVR (NVMe): Previous 12 hours (local NVMe — sub-second seek, 5s stream copy)
Warm DVR (R2):  12h to 48h (Cloudflare R2 — zero egress fees, fetched on-demand)
Permanent:      Saved clips permanently stored in R2 (per customer quota)
```

---

## Stream capacity per node

**Conservative scheduling target: ~20 active 1080p channels per node**

This is a scheduling guideline, not a hard MediaMTX limit. MediaMTX itself can
handle more, but the 20-stream target keeps nodes at ~70% of tested capacity,
leaving headroom for:
- Burst spikes (two streams starting simultaneously)
- Recording I/O peaks
- Forwarding spikes
- OS/agent overhead

### Variables that affect real capacity

| Factor | Impact |
|---|---|
| Bitrate per stream | Higher bitrate = more NVMe write throughput needed |
| Resolution | Affects memory buffer usage |
| FPS | Higher FPS = larger segments, more I/O |
| Number of forwarding destinations | Each destination multiplies outbound bandwidth |
| Recording enabled | NVMe write throughput becomes bottleneck |
| HLS segment size | Smaller segments = more metadata overhead |

### Before going to production: benchmark

Do not accept 20 as a hard limit. Benchmark your actual workload:

```bash
# Push N test streams simultaneously and monitor:
# - CPU usage (should stay below 70%)
# - NVMe write throughput: iostat -x 1
# - Network throughput: nload
# - Memory: free -h
# - MediaMTX API lag: curl http://127.0.0.1:9997/v3/metrics

# Increase N until one of the above starts degrading,
# then set your CAPACITY_STREAMS to ~70% of that number.
```

---

## NVMe sizing

### Formula

```
Required NVMe = (streams × avg_bitrate_mbps × 0.125) MB/s × DVR_hours × 3600 s
              × 1.15 safety margin
```

### Example calculation

```
20 streams × 4 Mbps average bitrate:
  = 80 Mbps total write = 10 MB/s sustained

For 48-hour DVR window:
  = 10 MB/s × 48h × 3600 = 1,728 GB ≈ 1.7 TB

With 1.15 safety margin: ~2 TB NVMe
```

### DVR window recommendations

| Use case | DVR window | NVMe needed (20 streams @ 4 Mbps) |
|---|---|---|
| Clip-only (no long DVR) | 6 hours | ~220 GB |
| Standard DVR | 24 hours | ~880 GB |
| Extended DVR | 48 hours | ~1.7 TB |
| Enterprise DVR | 72 hours | ~2.6 TB |

R2 archival runs continuously in the background — older segments are moved from
NVMe to R2 as the DVR window expires. The NVMe holds only the hot window.

### NVMe performance requirements

| Metric | Minimum | Recommended |
|---|---|---|
| Sequential write | 500 MB/s | 1+ GB/s |
| Random read IOPS | 50,000 | 100,000+ |
| Endurance (TBW) | High | Enterprise grade |

Use enterprise NVMe (e.g. Samsung PM9A3, WD Ultrastar DC). Consumer NVMe
drives degrade write performance under sustained I/O.

---

## Network bandwidth

### Inbound (RTMP ingest)

```
20 streams × 4 Mbps average = 80 Mbps inbound
```

### Outbound (forwarding)

```
Per stream with 2 forwarding destinations (YouTube + Facebook):
  = 4 Mbps × 2 destinations = 8 Mbps per stream
  = 20 streams × 8 Mbps = 160 Mbps outbound for forwarding

Total outbound (forwarding + HLS playback):
  ≈ 200–400 Mbps depending on viewer count
```

A 1 Gbps NIC is sufficient for most initial deployments (20 streams, 2 destinations).
For higher throughput or many destinations, plan for 10 Gbps.

---

## Memory

MediaMTX buffers stream data in memory for format conversion and HLS segment
assembly. Rule of thumb:

```
~500 MB base MediaMTX memory
+ ~100 MB per active 1080p stream
+ OS + agent overhead

20 streams: ~2.5 GB for MediaMTX
Recommended: 32 GB RAM (leaves large headroom for OS buffers, NVMe page cache)
```

---

## Scaling model

```
                 MediaMTX Node Pool

    MTX-01          MTX-02          MTX-03
    20 streams      20 streams      20 streams
    ACTIVE          ACTIVE          ACTIVE

    When pool reaches 70% overall capacity → provision MTX-04
    MTX-04 registers, agent starts heartbeat, scheduler begins assigning
    No disruption to streams on MTX-01/02/03
```

### When to add a node

Add a new media node when:
- Any node's `active_streams / capacity_streams` > 80% and growing
- Node CPU sustained > 70%
- NVMe write throughput approaching 80% of rated speed
- Any node disk usage approaching 80% of NVMe capacity

### Provider strategy

#### Vultr — All regions

```
Vultr High Performance AMD
  4 vCPU / 8 GB / 160 GB NVMe:   ~$48/month   ← MVP 2-stream pilot
  8 vCPU / 16 GB / 350 GB NVMe:  ~$96/month   ← scale-up (4+ streams)
  16 vCPU / 32 GB / 640 GB NVMe: ~$192/month  ← cluster anchor
```

Vultr Mumbai gives the lowest latency to Indian broadcasters.
For international coverage, add a second node in a different region
(Vultr London, Singapore, or New York) — the scheduler handles
region-aware stream placement automatically.

Benchmark the actual workload before committing. Advertised CPU core counts
don't always predict media server throughput. Run `benchmark-media-node.sh`
from `clippingtool-infra/scripts/` against your real stream parameters.
