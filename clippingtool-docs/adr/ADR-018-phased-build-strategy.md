# ADR-018: Solo engineer + AI build strategy — phased rollout over single big-bang deploy

**Status:** Accepted  
**Date:** 2025  
**Deciders:** Engineering lead

---

## Context

ClippingTool is being built by a single product engineer with AI assistance. The
architecture we've designed is the correct long-term destination: three-plane
separation, global multi-region, independent horizontal scaling, enterprise-grade
multi-tenancy.

However, the full architecture — deployed all at once — represents a very high
operational burden for one person. Specifically:

- 10+ servers across regions
- Complex distributed systems failure modes
- Months of infrastructure work before any customer can use the product
- High monthly costs before revenue

The risk is not that the architecture is wrong. The risk is **building too much
before proving the product**.

Additionally, AI assistance changes the speed of implementation considerably. AI
can generate correct-looking code quickly. The places where AI fails — race
conditions, tenant isolation completeness, transaction correctness, retry storm
prevention — require human attention and testing regardless of how fast the code
is written.

---

## Decision

Adopt a phased build strategy with explicit milestone gates. Each phase must be
stable in production before the next phase begins.

### The guiding principle

> Build the smallest architecture that has the same *boundaries* as the eventual
> enterprise architecture.

"Same boundaries" means:
1. The code never talks directly to a named server
2. Every scaling operation is additive (never disruptive)
3. Tenant isolation is enforced from day one
4. Every component is replaceable without rewriting other components

"Smallest" means:
- One MediaMTX node, not ten
- One FFmpeg worker, not a GPU fleet
- One Rust API instance, not a load-balanced cluster
- No Kubernetes, no Kafka, no service mesh

### The four phases

| Phase | Goal | Infrastructure | Monthly cost (approx) |
|---|---|---|---|
| 0 | Prove core loop locally | Local Docker only | $0 |
| 1 | First production system | 3 servers + managed services | ~$160/mo |
| 2 | First paying customers | Phase 1 + Stripe | ~$160/mo + transaction fees |
| 3 | Scale to demand | Add servers as needed | Linear with load |
| 4 | Regional expansion | New servers per region | Linear with regions |

### Phase gates

**Phase 0 → Phase 1 gate**:
- Core loop works end-to-end in local dev
- No hardcoded server names in application code
- Tenant isolation implemented (even if not fully tested yet)

**Phase 1 → Phase 2 gate**:
- All Milestone 1 and 2 checks from MVP_GUIDE.md are passing
- Multi-tenancy cross-tenant test suite passes
- DVR gap handling tested
- R2 archival pipeline tested
- No open security issues

**Phase 2 → Phase 3 gate**:
- At least one paying customer using the system reliably
- Billing webhook idempotency tested
- Usage limits actually enforced (not just recorded)

**Phase 3 → Phase 4 gate**:
- Actual geographic demand from customers in a target region
- Media node addition has been practiced and documented
- Cost model validated (revenue > hosting cost per region)

### The AI assistance model

AI helps with:
- Rust handler boilerplate
- SQL migrations
- SvelteKit component scaffolding
- FFmpeg command construction
- Dockerfile and docker-compose files
- Test scaffolding for pure functions
- Documentation

Human responsibility (cannot be delegated to AI):
- Tenant isolation correctness — personally verify with two real accounts
- Race conditions — personally review all concurrent code paths
- Transaction correctness — personally review all multi-step DB operations
- Retry storm prevention — personally verify backoff + dead-letter behavior
- Integration tests — personally write and maintain the critical path tests

See `MVP_GUIDE.md §12` for the complete breakdown.

---

## Consequences

### Positive
- Revenue generation possible within weeks, not months
- Infrastructure cost grows with revenue (not before it)
- Operational burden matches team size (one person)
- Failures are local (one node going down affects few customers at Phase 1)
- Shorter feedback loops on product-market fit

### Negative / tradeoffs
- Phase 1 has a single point of failure per component (one media node, etc.)
- A node failure at Phase 1 disrupts all active streams on that node
- No geographic redundancy until Phase 4

### Mitigations for Phase 1 single points of failure
- Supabase and Upstash are managed services with their own HA
- R2 is Cloudflare's globally distributed object storage
- Rust API can be restarted in ~10 seconds with `docker restart`
- MediaMTX can be restarted in ~5 seconds; streams re-establish automatically
- FFmpeg workers are stateless; jobs re-queue on restart
- The most expensive failure (media node crash) is recoverable:
  - Recording segments up to the crash point are preserved
  - New streams go to a replacement node
  - Users can be notified with a clear status message

### When to reconsider this strategy
If the business requires an SLA that single-node Phase 1 cannot satisfy (e.g., an
enterprise customer demanding 99.9% uptime on day one), move to Phase 3
infrastructure before signing that contract. Do not commit to SLAs that require
infrastructure you haven't built yet.

---

## References

- [MVP_GUIDE.md](../architecture/MVP_GUIDE.md) — Full phased build playbook
- [ADR-006](ADR-006-no-kubernetes-mvp.md) — No Kubernetes at MVP
- [ADR-017](ADR-017-global-multi-region.md) — Regional expansion strategy
- [SCALING_PLAYBOOK.md](../architecture/SCALING_PLAYBOOK.md) — How to scale each axis
