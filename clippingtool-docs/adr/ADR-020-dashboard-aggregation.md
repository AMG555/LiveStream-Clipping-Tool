# ADR-020: Dashboard Statistics Aggregation Strategy

**Date:** 2025-01-07
**Status:** Accepted
**Deciders:** Engineering
**Tags:** dashboard, metrics, aggregation, performance

---

## Context

The frontend dashboard page needs four aggregate metrics per organization:

1. **Live channels** — count of streams with `actual_state = 'live'`
2. **Clips today** — count of clips created since UTC midnight
3. **Storage used (GB)** — approximate total across recording segments + assets
4. **Jobs pending** — count of processing_jobs with `status IN ('pending','running')`

It also needs a recent activity feed (last 20 events) derived from `audit_logs`.

The question is: how do we compute these efficiently and where?

---

## Decision

### Approach: Direct SQL aggregates per request (MVP)

For the MVP, the dashboard stats are computed by 5 lightweight SQL `COUNT`/`SUM` queries
executed per request against the PostgreSQL database.

```
GET /v1/dashboard/stats?organization_id=<uuid>
  → COUNT streams WHERE actual_state='live'           ← indexed on organization_id + actual_state
  → COUNT clips WHERE created_at >= today              ← partial index candidate
  → COUNT processing_jobs WHERE status IN (...)        ← indexed
  → SUM recording_segments.size                        ← approximation
  → SUM assets.size_bytes                              ← approximation
```

The activity feed queries `audit_logs ORDER BY created_at DESC LIMIT 20` — a single indexed scan.

### Why not a pre-computed materialized view?

- With typical org sizes at MVP launch (<100 streams, <10k clips), direct aggregates
  complete in <5ms. Materialized views add complexity without benefit at this scale.
- Adding `CONCURRENTLY REFRESH` scheduling would require a separate background task.

### Why not Redis counters?

- Redis counters require careful invalidation logic. They become stale on crash/restart.
- The counters would need to be initialized from PostgreSQL anyway.
- Direct SQL is authoritative and simpler for MVP.

### Migration path to pre-aggregation

When per-org clip counts exceed ~1M rows or dashboard latency exceeds 50ms p95:

1. Add `organization_stats` materialized view refreshed every 60s via background task.
2. Add Redis cached layer (TTL 30s) in front of `/v1/dashboard/stats`.
3. Promote to streaming aggregation via the event bus (see ADR-012).

---

## Consequences

**Positive:**
- No additional infrastructure for MVP
- Always consistent (reads from authoritative tables)
- Simple to implement, test, and debug
- Easy to extend (add more counters without schema changes)

**Negative:**
- Per-request cost grows with org data size (mitigated by PostgreSQL indexes)
- Simultaneous dashboard loads by many users hit the DB (acceptable at MVP scale)

---

## Implementation Notes

- `recording_segments.size` is written by the media-node segment reporter in bytes
- `assets.size_bytes` is written at upload time
- Both columns may be NULL for legacy rows → use `COALESCE(SUM(...), 0)`
- `actual_state` is indexed; `created_at` should have an index on `clips(organization_id, created_at)`
- The 3-layer multi-tenancy (Rust auth → RLS → R2 namespace) still applies

---

## Related ADRs

- ADR-011: Media Orchestrator (source of actual_state transitions)
- ADR-013: Worker Pool Specialization (source of processing_jobs)
- ADR-012: Event Bus (future streaming aggregation path)
