# ClippingTool — MVP Guide

> **The goal is not to build the enterprise architecture. The goal is to build
> the smallest architecture that has the same boundaries as the eventual
> enterprise architecture.**

This guide is the single source of truth for what to build first, what to defer,
and what the boundaries between components must look like so everything stays
replaceable as you grow.

---

## Table of contents

1. [Honest complexity map](#1-honest-complexity-map)
2. [The real risk: building too much at once](#2-the-real-risk-building-too-much-at-once)
3. [The only thing that matters: clean interfaces](#3-the-only-thing-that-matters-clean-interfaces)
4. [Phase 0 — Local dev: prove the core loop](#4-phase-0--local-dev-prove-the-core-loop)
5. [Phase 1 — First production deploy: single-node](#5-phase-1--first-production-deploy-single-node)
6. [Phase 2 — First paying customers: multi-tenancy + billing](#6-phase-2--first-paying-customers-multi-tenancy--billing)
7. [Phase 3 — Scale what hurts: add nodes, not architecture](#7-phase-3--scale-what-hurts-add-nodes-not-architecture)
8. [Phase 4 — Regional expansion: no migration required](#8-phase-4--regional-expansion-no-migration-required)
9. [Things to never build prematurely](#9-things-to-never-build-prematurely)
10. [The DVR complexity traps](#10-the-dvr-complexity-traps)
11. [The multi-tenancy must-haves](#11-the-multi-tenancy-must-haves)
12. [What AI can and cannot do](#12-what-ai-can-and-cannot-do)
13. [The test suite you must write yourself](#13-the-test-suite-you-must-write-yourself)
14. [Minimum viable infrastructure](#14-minimum-viable-infrastructure)
15. [Milestone definitions](#15-milestone-definitions)

---

## 1. Honest complexity map

| Area | Difficulty | Phase |
|---|---|---|
| SvelteKit frontend | Medium | 0 |
| Rust API + Supabase Auth | Low–Medium | 0 |
| Supabase PostgreSQL | Low–Medium | 0 |
| Single MediaMTX node | Medium | 0 |
| Single FFmpeg worker | Medium | 0 |
| 48h DVR (rolling buffer) | High | 1 |
| Live clipping (copy path) | High | 1 |
| YouTube/Facebook restreaming | Medium–High | 1 |
| Multi-tenancy + RBAC | Medium | 1 |
| Billing integration | Medium | 2 |
| Usage limits enforcement | Medium | 2 |
| Multiple MediaMTX nodes | Medium | 3 |
| Automatic placement scoring | Medium | 3 |
| FFmpeg worker pool | Medium | 3 |
| Global multi-region | Very High | 4 |
| HA/failover | Very High | 4 |
| GPU transcoding | High | 4 |
| OpenTelemetry tracing | High | 4 |

**The dangerous part is the combination, not any individual component.**

Do not try to build Phase 4 before Phase 1 is working.

---

## 2. The real risk: building too much at once

You do **not** need this on day one:

```
             GLOBAL ORCHESTRATOR
                    │
      ┌─────────────┼─────────────┐
      ▼             ▼             ▼
    India         Europe          US
      │             │             │
    MTX × N        MTX × N       MTX × N
      │             │             │
   FFmpeg × N    FFmpeg × N   FFmpeg × N
```

That is an excellent **destination** but a terrible **starting point** for a solo
engineer. Operating that on day one means spending months on infrastructure instead
of learning what customers actually need.

Start with this instead — it is much simpler than it looks:

```
Cloudflare
    │
SvelteKit (Cloudflare Pages)
    │
Rust API  (1 server)
    │
Supabase  (Auth + PostgreSQL)
    │
Redis     (Upstash)
    │
MediaMTX  (1 server + NVMe)
    │
FFmpeg    (1 server)
    │
R2        (Cloudflare)
```

This can handle dozens of concurrent 1080p streams, multiple editors, and real
paying customers. It is not a prototype — it is a production system.

The difference between Phase 1 and Phase 4 is **not architecture**. The
provider/orchestrator abstractions are already in place. The difference is
**how many instances** you run.

---

## 3. The only thing that matters: clean interfaces

The code already has this correct. Preserve it.

The Rust API must **never** know which specific server a stream is on. It knows:

```
media_nodes table
    id
    name
    region
    provider  (mediamtx)
    state     (PROVISIONING | ACTIVE | DRAINING | MAINTENANCE | OFFLINE)
    rtmp_url
    api_url
    capacity_streams
    active_streams
    ...
```

All stream operations go through `OrchestratorService`:

```rust
// ✓ Correct — talk to the abstraction
orchestrator.create_stream(request).await?;
orchestrator.start_recording(stream_id).await?;
orchestrator.get_stream_health(stream_id).await?;

// ✗ Wrong — talk directly to a provider
mediamtx_client.post("/v3/paths/add", ...).await?;
```

With a single node, the placement scheduler always picks that one node. When you
add a second node, it immediately participates in placement with no code changes.
That is the property worth protecting.

**The abstraction is already built. Do not shortcut around it.**

---

## 4. Phase 0 — Local dev: prove the core loop

**Goal**: A developer can run `make dev` and complete the full user journey
end-to-end on their laptop.

**Success criteria**:

```
1. Start local dev stack (make dev)
2. Register account → Supabase Auth
3. Create organization
4. Create stream → MediaMTX assigns RTMP URL
5. Push RTMP from OBS/ffmpeg
6. See HLS playback in browser
7. Recording segments appear in database
8. Select time range → create clip job
9. FFmpeg processes → writes to R2 (simulated)
10. Clip status → complete
11. Download clip
```

If you can do that loop reliably in dev, the production deploy is mechanical.

**What you are NOT proving in Phase 0**:
- Multi-tenancy isolation (test that separately)
- Billing (not yet)
- DVR recovery after crash (later)
- Multiple concurrent editors (later)

### Local dev command

```bash
cd clippingtool-infra
cp .env.example .env        # fill in secrets
make dev                    # starts everything
make smoke-test             # verifies the core loop
```

---

## 5. Phase 1 — First production deploy: single-node

**Infrastructure (total: 3 servers + managed services)**:

```
Cloudflare (free tier + R2)
    Frontend: SvelteKit → Cloudflare Pages
    Storage:  R2 bucket

Supabase (free/pro tier)
    Auth + PostgreSQL (session-mode port 5432)

Upstash Redis (pay-per-use)
    Job queues + cache

Server 1: API (2 vCPU, 4 GB RAM, ~$12/mo Vultr vc2-2c-4gb)
    Rust API container

Server 2: Media (4 vCPU, 8 GB, 160 GB NVMe, ~$48/mo Vultr vhp-4c-8gb)
    MediaMTX
    Media agent

Server 3: Worker (4 vCPU, 8 GB, 180 GB NVMe, ~$48/mo Vultr vhp-4c-8gb)
    FFmpeg worker (copy + cpu + thumbnail pools)
```

**Total infrastructure cost at launch: ~$108/month.**

That supports ~15–20 concurrent 1080p channels. Real paying customers.

### Deploy sequence

```bash
# 1. Set env vars
export DEPLOY_HOST_API=<api-server-ip>
export DEPLOY_HOST_MEDIA=<media-server-ip>
export DEPLOY_HOST_WORKER=<worker-server-ip>

# 2. Run migrations against Supabase
cd clippingtool-infra
make migrate-production    # applies pending SQL migrations

# 3. Deploy API
make deploy-api VERSION=<git-sha>

# 4. Deploy media node (includes MediaMTX + agent)
make deploy-media-node VERSION=<git-sha>

# 5. Deploy worker
make deploy-worker VERSION=<git-sha>

# 6. Verify
make health-production
```

### Phase 1 feature gate

These features are ENABLED in Phase 1:
- ✅ User auth (Supabase Auth)
- ✅ Organizations + RBAC
- ✅ Create streams (single MediaMTX node)
- ✅ RTMP ingest + HLS playback
- ✅ YouTube/Facebook forwarding
- ✅ 24–48h rolling DVR (local NVMe)
- ✅ Near-instant clip creation (stream copy path)
- ✅ Clip export (transcode path)
- ✅ Thumbnail generation
- ✅ R2 storage
- ✅ Multiple simultaneous editors (async job queue)
- ✅ Basic notifications (SSE)

These are DEFERRED to Phase 2:
- ⏳ Billing/subscriptions
- ⏳ Usage limits enforcement
- ⏳ Org invitations via email
- ⏳ DPDP compliance features (consent, data rights)

---

## 6. Phase 2 — First paying customers: multi-tenancy + billing

Before charging anyone, these must work correctly:

### Multi-tenancy checklist

Every query that returns data must be verified against this test:

```
Tenant A's editor CANNOT see Tenant B's:
  - streams
  - recordings
  - clips
  - assets
  - destinations
  - processing jobs
  - billing information
```

Test this with two real user accounts in two organizations. Try to access each
other's resources by guessing UUIDs. Every such request must return 404 (not 403
— returning 403 leaks that the resource exists).

The three-layer model is already in the code:
1. Rust middleware: checks `organization_id` membership before any DB call
2. PostgreSQL RLS: `SET LOCAL app.current_org_id = $1` on every connection
3. R2 namespace: `org/{organization_id}/...` enforced in storage layer

**Do not deploy billing until all three layers are tested.**

### Billing integration

Use Stripe. Specifically:
- Stripe Checkout for subscription creation
- Stripe Customer Portal for self-service plan management
- Stripe webhooks for subscription lifecycle events
- Stripe usage-based billing for overage charges

The `billing` domain (not yet scaffolded) should contain:

```rust
// clippingtool-api/src/billing/
//   mod.rs            — BillingService
//   handlers.rs       — /v1/billing/* routes
//   repository.rs     — read/write billing records
//   stripe.rs         — Stripe API adapter
//   webhook.rs        — Stripe event handler
//   usage.rs          — metered usage aggregation
```

The Stripe webhook endpoint is the **only** place that should update subscription
status. Never trust the frontend to report successful payment.

---

## 7. Phase 3 — Scale what hurts: add nodes, not architecture

By Phase 3 you have real traffic. You will see one of three bottlenecks:

### Bottleneck A: Too many live streams for one media node

**Signal**: `active_streams / capacity_streams > 0.70` on your one MediaMTX node,
or network approaching 800 Mbps.

**Fix**: Add a second media server. The agent registers it automatically.
The placement scheduler immediately considers it for new streams.
Existing streams are not touched.

```bash
# Provision new server
ssh admin@<new-media-ip> "mkdir -p /opt/clippingtool"
scp servers/media-node/docker-compose.yml \
    servers/media-node/.env \
    admin@<new-media-ip>:/opt/clippingtool/

# Deploy
ssh admin@<new-media-ip> "cd /opt/clippingtool && docker compose up -d"

# Verify registration
curl https://api.clippingtool.com/v1/media-nodes | jq '.data[].name'
```

Zero code changes. Zero migration. Existing streams continue unaffected.

### Bottleneck B: Clip processing queue backing up

**Signal**: `clip-copy` or `clip-transcode` queue depth growing, job latency
increasing.

**Fix**: Add another FFmpeg worker. New jobs distribute automatically.

```bash
# Same deploy pattern as above with servers/worker/
```

### Bottleneck C: API latency

**Signal**: p99 request latency > 200ms, CPU > 70% on API server.

**Fix**: Add a second API instance behind Cloudflare load balancing.
The API is completely stateless — adding a second instance requires no configuration
changes.

---

## 8. Phase 4 — Regional expansion: no migration required

The database schema already has these columns on `media_nodes`:

```sql
country           text      -- ISO-3166-1 alpha-2
city              text
processing_region text
latitude          double precision
longitude         double precision
latency_profile   jsonb     -- operator-measured RTT per country
network_quality_score int
```

The placement scheduler already uses 5-dimension scoring including geo proximity.

To add an India region:
1. Provision servers in Mumbai
2. Set `NODE_REGION=in-south-1` and `NODE_COUNTRY=IN` in `.env`
3. Deploy the same docker-compose files
4. The agent registers with its geo metadata
5. New streams from Indian broadcasters automatically prefer the Mumbai nodes

No code changes. No migration. No disruption to existing streams.

---

## 9. Things to never build prematurely

These will consume enormous engineering time and provide zero value at the stage
you're at. Defer aggressively.

| Anti-pattern | Why it's dangerous | When to actually build it |
|---|---|---|
| Kubernetes | Adds operational complexity equivalent to a second full-time engineer | When you have a dedicated ops team |
| Kafka / event streaming | Solves problems you don't have at < 1000 streams | When Redis BLPOP queue depth is actually a bottleneck |
| Service mesh (Istio, Linkerd) | Debugging is harder than the problems it solves | Same as Kubernetes |
| Multi-region active-active PostgreSQL | Extremely complex, very expensive, rarely needed | When a single Supabase region genuinely can't handle your write volume |
| GPU fleet | High cost, complex scheduling | When CPU transcode queue is the actual bottleneck with proven demand |
| Custom WebRTC stack | Months of work, MediaMTX WebRTC is sufficient for current requirements | When sub-500ms WebRTC ingest becomes a proven customer requirement |
| Custom CDN | Cloudflare handles this extremely well already | Never |
| HA/backup inputs | Valuable but complex | After you have enough streams that node loss causes significant revenue impact |
| Per-microservice databases | Makes transactions impossible, complex ops | Never for a product this size |

---

## 10. The DVR complexity traps

"Keep 48 hours of recording" sounds simple. It is not.

### Questions you must answer before going to production

1. **Storage math**: 1 stream × 1080p × 4 Mbps × 172,800 seconds = ~86 GB per stream.
   10 concurrent streams = ~860 GB on NVMe per 48h window.
   Size your NVMe accordingly.

2. **Segment cleanup**: You need a cron/systemd timer that deletes segments older
   than the retention window. Without it, the disk fills and MediaMTX stops recording.

3. **Segment index**: Recording segments are tracked in `recording_segments` table
   (stream_id, start_time, end_time, storage_path, status). The clip creation query
   uses this to find the right `.ts` files for a given time range.

4. **Missing segments**: If a stream drops and reconnects, there will be a gap.
   Your clip creation code must handle this gracefully (skip the gap, warn the user,
   or fail with a clear error — not silently produce a corrupt clip).

5. **Node crash recovery**: If a MediaMTX node crashes, segments on NVMe may be
   incomplete (`.ts` file cut mid-segment). Your segment reporter must handle this
   (5-second age threshold before reporting a segment as complete is already in
   the agent code).

6. **R2 archival**: After the rolling window expires, segments are archived to R2
   for long-term storage. The `sync-to-r2.sh` script and
   `POST /v1/recordings/segments/:id/archived` endpoint handle this.
   Test this path — it's where data loss happens if misconfigured.

### The correct mental model

```
NVMe  = hot buffer (fast writes, limited size, 24–72h)
R2    = cold archive (cheap, durable, unlimited)

Clip from last 2 hours  → read from NVMe
Clip from last week     → read from R2
Clip spanning both      → read from both
```

---

## 11. The multi-tenancy must-haves

These are not optional. Ship none of them broken.

### 1. Every query must be scoped

```rust
// ✗ Wrong — no tenant scope
sqlx::query!("SELECT * FROM clips WHERE id = $1", clip_id)

// ✓ Correct — always scope to org
sqlx::query!(
    "SELECT * FROM clips WHERE id = $1 AND organization_id = $2",
    clip_id,
    organization_id
)
```

### 2. RLS is your second line of defense

The Rust middleware is your first line. PostgreSQL RLS is your second. If the Rust
code has a bug that leaks the wrong `organization_id`, RLS catches it.

```sql
-- Every protected table has this policy
CREATE POLICY clips_tenant_isolation ON clips
  USING (organization_id = current_setting('app.current_org_id')::uuid);
```

**Critical**: Use session-mode pooler (port 5432). Transaction-mode (port 6543)
silently breaks `SET LOCAL` and makes RLS return empty results.

### 3. R2 namespace is your third line

Every file path includes the org ID:

```
org/{organization_id}/clips/{clip_id}/output.mp4
org/{organization_id}/recordings/{stream_id}/{segment}.ts
org/{organization_id}/thumbnails/{clip_id}.jpg
```

Users receive time-limited signed URLs (15 minutes max), never permanent credentials.

### 4. Error messages must not leak existence

```rust
// ✗ Wrong — leaks that the clip exists but belongs to another tenant
return Err(AppError::Forbidden);

// ✓ Correct — attacker cannot distinguish "doesn't exist" from "not yours"
return Err(AppError::NotFound("clip not found".into()));
```

---

## 12. What AI can and cannot do

### AI is reliable for

- Writing Rust handler boilerplate from spec
- SQL migrations with standard patterns
- SvelteKit components from design mockups
- FFmpeg command construction for known operations
- Dockerfile and docker-compose scaffolding
- Test cases for pure functions
- Documentation and ADRs
- Configuration files (MediaMTX YAML, Prometheus config)
- Error message copy
- API client code

### AI is unreliable for

These require you to personally understand, review, and test:

| Concern | Why AI gets it wrong |
|---|---|
| Race conditions in concurrent job processing | AI sees one path; races require thinking about ALL concurrent paths simultaneously |
| Tenant isolation completeness | AI may write correct-looking code that misses one query path |
| Database transaction correctness | AI often produces plausible but incorrect transaction boundaries |
| Retry storm prevention | AI implements retries correctly but misses backoff + jitter + dead-letter cases |
| Orphaned resource cleanup | AI writes happy-path code; cleanup on partial failure is hard |
| Billing webhook idempotency | Stripe can send the same event multiple times; AI often forgets the idempotency key check |
| FFmpeg resource exhaustion | AI produces correct FFmpeg commands but doesn't bound concurrent processes |
| MediaMTX failure modes | AI doesn't know what happens when MediaMTX drops a stream mid-recording |

**Your personal responsibility**: write integration tests that cover these cases.
Not unit tests — integration tests that exercise the full stack.

---

## 13. The test suite you must write yourself

AI cannot reliably write these tests because they require understanding system
behavior, not just code correctness.

### Critical test categories

**Tenant isolation tests**:
```
Given: User A in Org A, User B in Org B
When:  User A creates a clip
Then:  User B cannot read that clip (even with the correct UUID)
       User B gets 404, not 403
```

**DVR gap handling**:
```
Given: Stream with a 5-minute recording gap (simulate by deleting segments)
When:  User requests a clip spanning the gap
Then:  API returns an error or partial clip, not a corrupt file
       Error message is user-readable
```

**Concurrent clip jobs**:
```
Given: 3 editors request export of the same clip simultaneously
When:  All three requests hit the API
Then:  Exactly 3 jobs are created in Redis (no deduplication bug)
       Exactly 3 jobs complete (no job duplication)
       All 3 editors receive completion notification
```

**Worker failure + retry**:
```
Given: FFmpeg worker crashes mid-job
When:  New worker starts
Then:  Job is retried (from Redis dead-letter or re-queue)
       Job is not silently lost
       Job does not run more than max_retries times
```

**Media node failure**:
```
Given: Active stream on MediaMTX-01
When:  MediaMTX-01 goes offline
Then:  Stream is marked degraded in the database
       Operator is alerted
       Recording segments up to failure point are preserved
       New stream assignments go to other nodes
```

---

## 14. Minimum viable infrastructure

For the first version of each phase:

### Phase 0 (local dev)

```bash
make dev           # Full local stack: API + PostgreSQL + Redis + MediaMTX + agent + worker
make dev-minimal   # Minimal: API + PostgreSQL + Redis only (no media)
```

### Phase 1 (first production)

```
3 servers + Supabase + Upstash + Cloudflare
Total: ~$160/month
Capacity: 15–20 concurrent 1080p streams
```

### Phase 2 (+billing)

```
Add Stripe (no new servers)
```

### Phase 3 (+scale)

```
Add media server(s) and/or worker server(s) as needed
No code changes required
```

### Phase 4 (+regions)

```
Add media + worker servers in new region
Update NODE_REGION + NODE_COUNTRY env vars
No code changes required
```

---

## 15. Milestone definitions

### Milestone 1: Core loop works
- [ ] User can create an account and organization
- [ ] User can create a stream and get an RTMP URL
- [ ] Stream can be pushed from OBS
- [ ] HLS playback works in browser
- [ ] Recording segments appear in database
- [ ] Clip can be created from a time range
- [ ] Clip appears in R2

### Milestone 2: Production stability
- [ ] 48-hour DVR works with segment cleanup
- [ ] Clip creation handles missing segments gracefully
- [ ] Multi-tenancy isolation passes cross-tenant test suite
- [ ] MediaMTX agent heartbeat and reconciler working
- [ ] API errors never expose stack traces or internal details
- [ ] R2 archival pipeline working

### Milestone 3: Ready for customers
- [ ] Billing integration (Stripe)
- [ ] Usage limits enforced per plan
- [ ] DPDP consent + data rights requests
- [ ] Email invitations for organization members
- [ ] YouTube/Facebook restreaming working

### Milestone 4: Scale
- [ ] Second media node added with zero disruption
- [ ] Second FFmpeg worker added with zero disruption
- [ ] Load tested to target concurrent stream count

Each milestone is a production deploy. Do not attempt multiple milestones in one deploy.

---

## See also

- [ADR-006](../adr/ADR-006-no-kubernetes-mvp.md) — Why no Kubernetes at MVP
- [ADR-017](../adr/ADR-017-global-multi-region.md) — When and how to go multi-region
- [ADR-018](../adr/ADR-018-phased-build-strategy.md) — Solo engineer build strategy
- [SCALING_PLAYBOOK.md](SCALING_PLAYBOOK.md) — How to scale each component
- [RUNBOOK-first-stream.md](../runbooks/RUNBOOK-first-stream.md) — Step-by-step first stream
- [RUNBOOK-add-media-node.md](../runbooks/RUNBOOK-add-media-node.md) — Adding capacity
