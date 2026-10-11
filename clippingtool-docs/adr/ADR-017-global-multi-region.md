# ADR-017: Global multi-region media and processing cluster orchestration

**Status:** Accepted  
**Date:** 2025  
**Deciders:** Engineering lead

---

## Context

The initial architecture assumed a single region. As the product scales to serve broadcasters in India, Southeast Asia, Europe, and the US, two problems emerge:

1. **Ingest latency** — An RTMP push from Mumbai to a US-east media node adds ~200 ms of buffering jitter and increases packet-loss probability, degrading stream stability for 24/7 channels.

2. **Processing egress cost** — Clip extraction reading from a US media node and writing to R2 from a EU FFmpeg worker crosses two region boundaries unnecessarily.

The architecture must support geo-aware stream placement and regional FFmpeg co-location without requiring stream migration when adding capacity.

---

## Decision

### 1. MediaMTX node pool is global and region-tagged

Every `media_nodes` row carries:

```
country          text        -- ISO-3166-1 alpha-2 (e.g. "IN", "SG", "DE", "US")
city             text        -- human-readable (e.g. "Mumbai", "Singapore")
processing_region text       -- coarse region slug (e.g. "in-south-1", "ap-southeast-1")
latitude         double precision
longitude        double precision
latency_profile  jsonb       -- operator-measured P50 RTT by country {"IN": 12, "SG": 28, ...}
network_quality_score int    -- 0-100, rewards nodes with better YouTube/Facebook peering
```

### 2. Five-dimension placement scoring

When a stream is created, the scheduler scores all healthy candidate nodes:

```
score = slot(35%) + cpu(20%) + network(20%) + disk(10%) + geo(15%)
```

**Geo scoring priority order:**

1. `latency_profile` JSON lookup — uses operator-measured P50 RTT, gives the most accurate score
2. Haversine distance from `(broadcaster_lat, broadcaster_lon)` — fallback when latency data absent
3. Country-match bonus — +12/15 points if node country matches broadcaster country
4. Neutral fallback — 7.5/15 points when no location data is available at all

**Broadcaster location** is extracted from the `CF-IPCountry` header at stream creation time. `T1` (Tor exit nodes) is filtered and treated as unknown location.

### 3. Processing region co-location

`media_nodes.processing_region` identifies the regional FFmpeg pool that should handle clips from streams on that node.

Phase 1 (current): The `preferred_processing_region` field is included in the Redis job envelope payload. FFmpeg workers consume from shared queues but log the preferred region for observability.

Phase 2: Region-scoped Redis queues:
```
queue:clip-copy:in-south-1
queue:clip-copy:ap-southeast-1
queue:clip-copy:eu-west-1
queue:clip-copy:us-east-1
```

Workers set `WORKER_POOL_TYPE` and `WORKER_REGION` env vars and consume only from their region's queues.

### 4. No stream migration

Existing live streams are **never moved** to rebalance load. Assignment is permanent for the lifetime of the stream. A new stream always goes to the highest-scoring node at creation time.

### 5. Node lifecycle for capacity addition

To add a new region:

```
1. Provision server in target DC
2. Install MediaMTX + agent
3. Agent POSTs /v1/media-nodes/register with geo fields
4. Node enters PROVISIONING → ACTIVE state
5. Scheduler immediately considers the node for new streams
6. Existing streams on other nodes are unaffected
```

No restarts. No migrations. No architecture changes required.

### 6. `region_processing_map` table

A managed lookup table maps media regions to processing regions:

```sql
CREATE TABLE region_processing_map (
  media_region       text PRIMARY KEY,
  processing_region  text NOT NULL,
  fallback_region    text,
  updated_at         timestamptz DEFAULT now()
);
```

This allows the operator to override which FFmpeg pool handles a given media region without redeploying code.

---

## Supported regions (initial rollout)

| Region slug | Location | MediaMTX nodes | FFmpeg workers |
|---|---|---|---|
| `in-south-1` | Mumbai, India | MTX-IN-01, MTX-IN-02 | FF-IN-01 |
| `ap-southeast-1` | Singapore | MTX-SG-01 | FF-SG-01 |
| `eu-west-1` | Frankfurt / Amsterdam | MTX-EU-01, MTX-EU-02 | FF-EU-01 |
| `us-east-1` | Ashburn / New York | MTX-US-01, MTX-US-02 | FF-US-01 |

Nodes within a region share the same `processing_region`. R2 is global — clips are written to the same bucket regardless of origin region, under `org/<org-id>/clips/...` namespacing.

---

## Consequences

### Positive
- Low-latency RTMP ingest for broadcasters globally
- Reduced cross-region egress cost for clip processing
- Zero-disruption capacity addition — additive, not disruptive
- `network_quality_score` rewards nodes with better YouTube/Facebook peering, improving forwarding reliability

### Negative / tradeoffs
- Phase 2 region-scoped queues increase Redis key complexity slightly
- Operator must populate `latency_profile` manually for best geo scoring (haversine is the fallback)
- Country-level geo accuracy depends on Cloudflare's `CF-IPCountry` header accuracy (~99.9% for major ISPs)

---

## References

- Migration 010: `clippingtool-infra/migrations/010_global_regions.sql`
- `clippingtool-api/src/media_orchestrator/placement/scheduler.rs` — 5-dimension scoring implementation
- `clippingtool-api/src/streams/handlers.rs` — `CF-IPCountry` extraction
- `ARCHITECTURE.md` — global topology diagram
