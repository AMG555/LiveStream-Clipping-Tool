# Control Plane — Capacity Planning

---

## API server sizing

The Rust/Axum API is CPU and memory efficient. A single instance can handle
thousands of concurrent connections for typical SaaS workloads.

### Recommended starting spec

| Resource | Development | Production (single) | Production (HA pair) |
|---|---|---|---|
| vCPU | 1–2 | 4–8 | 4–8 × 2 instances |
| RAM | 1 GB | 8–16 GB | 8 GB × 2 |
| Disk | 20 GB SSD | 100+ GB SSD | 100 GB SSD |
| Network | 100 Mbps | 1 Gbps | 1 Gbps |

The API is **stateless** — scale horizontally by adding instances behind a
load balancer. No sticky sessions required.

### When to scale

Scale the API when:
- P99 request latency > 500ms
- CPU sustained > 70%
- Memory sustained > 80%
- Connection pool wait time increasing (`DATABASE_MAX_CONNECTIONS` exhausted)

### Database connections

Each API instance holds up to `DATABASE_MAX_CONNECTIONS` connections
(default: 20). With 3 API instances that's 60 connections to PostgreSQL.

Supabase free/pro tiers support 60–200 connections depending on plan.
For higher connection counts, use PgBouncer (session mode, port 5432) in
front of PostgreSQL — **never the Supabase transaction pooler (port 6543).**

---

## PostgreSQL sizing

Managed on Supabase. Start on the smallest plan that fits your connection
and storage requirements:

| Plan | Max connections | Storage | When to use |
|---|---|---|---|
| Free | 60 | 500 MB | Development only |
| Pro | 200 | 8 GB | Early production |
| Team | 200 | Scalable | Growing production |
| Enterprise | Custom | Custom | Large scale |

Index strategy — most-queried columns already indexed in migrations:
- `clips(organization_id, status)`
- `recording_segments(stream_id, start_time, end_time)`
- `streams(organization_id, actual_state)`
- `memberships(user_id, organization_id)`

---

## Redis sizing

Managed on Upstash (or self-hosted). Redis usage:
- Job queue payloads (typically <10 KB per job)
- Rate limiting counters (TTL-based, small)
- Optional: response cache (not yet implemented)

Upstash free tier (10,000 commands/day) is sufficient for development.
Production: Upstash Pay-as-you-go or Pro. A typical deployment with
50 concurrent editors processes well under 1M Redis commands/day.

---

## Scaling model

```
          SCALE INDEPENDENTLY

    ┌──────────────────┐
    │    Rust API      │
    │  +1 / +2 / +N   │
    └──────────────────┘
    (stateless — add instances freely)

    ┌──────────────────┐
    │   PostgreSQL     │
    │  vertical only   │
    └──────────────────┘
    (or read replicas for analytics — not for write traffic)

    ┌──────────────────┐
    │     Redis        │
    │  managed HA      │
    └──────────────────┘
    (Upstash handles HA automatically)
```

The control plane does NOT need to scale in proportion to media or
processing plane capacity. A 2-instance API pair can comfortably
orchestrate 100+ media nodes and 50+ FFmpeg workers.
