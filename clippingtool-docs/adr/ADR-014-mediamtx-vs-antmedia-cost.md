# ADR-014: MediaMTX as the sole media server

**Status:** Accepted — closed
**Date:** 2025
**Deciders:** Engineering team

---

## Decision

**MediaMTX is the only media server provider.** No other provider will be introduced.

---

## Rationale

1. **MIT license** — zero software cost at any scale; no per-instance fees
2. **All required features covered** — RTMP ingest, HLS playback, SRT ingest, RTMP forwarding to YouTube/Facebook, server-side recording, WebRTC (partial, sufficient for MVP)
3. **Operational simplicity** — one codebase, one integration, no placement routing across provider types
4. **Cost** — a proprietary alternative (e.g. Ant Media Enterprise) adds ~$109–$163/node/month in license fees that scale linearly with the cluster; MediaMTX adds $0

---

## MediaMTX capacity model — important note

Capacity is NOT simply "20 streams per node". The actual limits depend on:

| Variable                | Impact                                              |
|-------------------------|-----------------------------------------------------|
| Resolution              | 4K uses 4–16× more CPU and network than 720p        |
| Bitrate per stream      | 5 × 8 Mbps streams use same bandwidth as 40 × 1 Mbps|
| Restream destinations   | Each YouTube/Facebook destination doubles outbound  |
| DVR recording           | NVMe write throughput becomes the bottleneck        |
| Segment duration        | Shorter segments = more write IOPS                  |
| Network card saturation | 1 Gbps NIC = ~800 Mbps usable bandwidth             |

**Benchmark before declaring capacity.** The scheduler's `capacity_streams`
column should be set to ~70% of the actual benchmarked limit, not a theoretical
estimate. The `benchmark_streams`, `benchmark_bitrate_kbps`, and
`benchmark_at` columns in `media_nodes` exist for this documentation.

---

## Consequences

- MediaMTX is the only media server. No license cost at any scale.
- Capacity is set conservatively (70%) based on benchmarks, not theoretical limits.
- When the `actual_state` of streams on a node reaches `degraded`, the monitoring
  alert should trigger a capacity review — not just add another node.
