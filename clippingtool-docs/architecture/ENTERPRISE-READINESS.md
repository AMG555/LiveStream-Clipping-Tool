# Enterprise Readiness Roadmap

**Document:** ENTERPRISE-READINESS.md  
**Status:** Approved  
**Version:** 1.0  
**Last updated:** 2024-01-01  
**Owner:** Platform Engineering

---

## Overview

The baseline architecture documented in `ARCHITECTURE.md` is the correct foundation for launch. This document describes the six enterprise-grade capabilities that are **not required for MVP** but **must be planned from day one** so the architecture does not require rework when they are needed.

Each section covers:
- What the gap is and why it matters
- What already exists in the MVP that partially addresses it
- What must be added and in which phase
- Concrete implementation guidance

---

## Table of Contents

1. [Per-Tenant Noisy-Neighbor Quotas](#1-per-tenant-noisy-neighbor-quotas)
2. [High-Availability Topology](#2-high-availability-topology)
3. [Secrets Management and KMS Envelope Encryption](#3-secrets-management-and-kms-envelope-encryption)
4. [SSO and SCIM Identity Federation](#4-sso-and-scim-identity-federation)
5. [Distributed Tracing with OpenTelemetry](#5-distributed-tracing-with-opentelemetry)
6. [Disaster Recovery and Compliance Posture](#6-disaster-recovery-and-compliance-posture)

---

## 1. Per-Tenant Noisy-Neighbor Quotas

### The problem

The MVP architecture places multiple tenants on shared MediaMTX nodes and shared FFmpeg worker pools. Without per-tenant limits, a single tenant can:

- Saturate a MediaMTX node's ingest capacity with many concurrent streams, starving other tenants on that node
- Flood the Redis job queue with clip export jobs, causing other tenants' jobs to wait minutes
- Generate excessive disk writes to the shared NVMe, causing I/O latency for co-located streams
- Exhaust API rate capacity through high-frequency polling

This is called the **noisy-neighbor problem** and it is the most common failure mode in multi-tenant SaaS at scale.

### What the MVP already has

- `organization_id` on every tenant-owned table
- PostgreSQL RLS enforces read/write isolation
- R2 namespace isolation (`org/<id>/`)

These prevent data leakage but do **not** prevent resource contention.

### Phase 5 implementation

#### 1.1 Organization quota table

```sql
CREATE TABLE organization_quotas (
    organization_id     UUID        PRIMARY KEY REFERENCES organizations(id),
    -- Streaming
    max_concurrent_streams          INTEGER     NOT NULL DEFAULT 5,
    max_bitrate_kbps_per_stream     INTEGER     NOT NULL DEFAULT 8000,
    max_total_bitrate_kbps          INTEGER     NOT NULL DEFAULT 30000,
    -- Storage
    max_recording_hours             INTEGER     NOT NULL DEFAULT 168,  -- 7 days
    max_asset_storage_gb            NUMERIC(10,2) NOT NULL DEFAULT 100,
    -- Processing
    max_concurrent_clip_jobs        INTEGER     NOT NULL DEFAULT 3,
    max_clip_duration_seconds       INTEGER     NOT NULL DEFAULT 3600,
    -- API
    api_rate_limit_per_minute       INTEGER     NOT NULL DEFAULT 300,
    -- Plan
    plan_tier                       TEXT        NOT NULL DEFAULT 'starter',
    updated_at                      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
```

#### 1.2 Quota enforcement in Rust API

Enforce at the service layer, **before** writing to the database or submitting a job:

```
POST /streams
  → StreamService::create()
    → QuotaService::check_concurrent_streams(org_id)
      → SELECT count(*) FROM streams WHERE organization_id = ? AND status = 'active'
      → compare against organization_quotas.max_concurrent_streams
      → return QuotaExceeded if over limit
```

Do the same check for:

| Action | Quota checked |
|--------|--------------|
| Create stream | `max_concurrent_streams` |
| Submit clip job | `max_concurrent_clip_jobs` |
| Upload asset | `max_asset_storage_gb` (running total) |
| Any API request | `api_rate_limit_per_minute` (Redis token bucket) |

#### 1.3 Redis token bucket for API rate limiting

```
Key:   rate_limit:{organization_id}
Type:  String (integer count)
TTL:   60 seconds (sliding window)

Algorithm:
  1. INCR rate_limit:{org_id}
  2. If result == 1: EXPIRE rate_limit:{org_id} 60
  3. If result > max_requests_per_minute: return 429
```

Use a Lua script for atomicity:

```lua
local key = KEYS[1]
local limit = tonumber(ARGV[1])
local current = redis.call('INCR', key)
if current == 1 then
    redis.call('EXPIRE', key, 60)
end
if current > limit then
    return 0
end
return 1
```

#### 1.4 MediaMTX per-tenant node isolation (Phase 6)

At scale, assign tenants to dedicated MediaMTX node pools rather than co-locating all tenants on all nodes:

```
Tier: starter
  → shared node pool (MTX-01, MTX-02, MTX-03)

Tier: professional
  → shared node pool (MTX-04, MTX-05)

Tier: enterprise
  → dedicated node pool (MTX-ACME-01, MTX-ACME-02)
```

This requires adding `node_pool_id` to `media_nodes` and `organization_quotas`.

#### 1.5 FFmpeg queue priority enforcement

Separate Redis queues by plan tier ensure lower-tier batch jobs do not delay higher-tier interactive exports:

```
Queue priority (highest to lowest):
  clip-copy:enterprise
  clip-copy:professional
  clip-copy:starter
  clip-transcode:enterprise
  clip-transcode:professional
  clip-transcode:starter
  thumbnail
  media-processing
```

Workers configured with `QUEUE_PRIORITY_ORDER` env var consume in order.

---

## 2. High-Availability Topology

### The problem

The MVP correctly deploys multiple MediaMTX nodes for capacity. However, each **live stream is assigned to exactly one node**. If that node fails:

- The RTMP connection drops
- The HLS feed goes dark
- The broadcaster's encoder must reconnect manually

This is acceptable for MVP. It is **not acceptable** for a production SaaS promising broadcast-grade reliability.

Additionally, "managed PostgreSQL with automated failover" and "managed Redis with persistence/failover" in the MVP spec are **not a reliability strategy** — they are a starting point. RTO and RPO must be explicitly documented and tested.

### Explicit RTO/RPO targets

| Component | RTO target | RPO target | Notes |
|-----------|-----------|-----------|-------|
| PostgreSQL | < 60 seconds | 0 (synchronous replica) | Managed provider handles promotion |
| Redis | < 30 seconds | ≤ 1 second (AOF every second) | Jobs in queue are durable; in-flight jobs must be retried |
| MediaMTX node | < 30 seconds per stream | 0 (stream must reconnect) | With HA, encoder reconnects to backup |
| Rust API | < 10 seconds | 0 (stateless) | Load balancer routes around failed instance |
| FFmpeg worker | 0 (jobs requeued) | 0 | Redis job visibility timeout handles this |

### Phase 5: PostgreSQL HA

The baseline "managed PostgreSQL" should explicitly include:

- **Synchronous standby replica** in a separate availability zone
- **Automated failover** tested and validated (not assumed)
- **Read replica** for non-critical reads (recording segment queries, audit log reads)
- **Connection pooling via PgBouncer** in **session mode** to avoid connection exhaustion during failover
  (**Never transaction mode** — `SET LOCAL app.current_org_id` used for RLS silently fails under transaction pooler)

Configure the Rust API with:
```
DATABASE_URL=postgres://...primary...     # writes
DATABASE_READ_URL=postgres://...replica...  # reads (optional, Phase 6)
```

### Phase 5: Redis HA

Configure Redis (managed) with:
- **Redis Sentinel** or **cluster mode** depending on provider
- **AOF persistence** enabled (appendfsync everysec)
- **Minimum 3-node cluster** for quorum

Job durability: use `BRPOPLPUSH` (or BLMOVE in Redis 6.2+) to move jobs to a processing list before execution. If the worker crashes, a separate recovery process requeues jobs from the processing list after a visibility timeout.

```
List: queue:clip-copy              ← pending jobs
List: queue:clip-copy:processing   ← in-flight jobs

Worker:
  1. BLMOVE queue:clip-copy queue:clip-copy:processing 0
  2. Process job
  3. On success: LREM queue:clip-copy:processing 1 <job>
  4. On failure: LPUSH queue:clip-copy <job>  (requeue with backoff)

Recovery process (runs every 30s):
  1. Scan queue:clip-copy:processing
  2. For jobs older than visibility_timeout: requeue
```

### Phase 5: MediaMTX primary/backup input

This is the highest-value HA investment for a live streaming SaaS.

```
Architecture:

Broadcaster encoder
  │
  ├── Primary RTMP → MTX-01 (primary node)
  │                      │
  └── Backup RTMP  → MTX-02 (backup node)
                         │
                     (standby, not forwarding)

MTX-01 health check fails
  │
  ↓
Rust control plane detects via /api/v3/paths
  │
  ↓
Promote MTX-02 to active forwarding
  │
  ↓
Live stream continues within ~10-15 seconds
```

Implementation requires:
1. Broadcasters are given **two RTMP URLs** (primary + backup) per channel
2. Both URLs accept the stream simultaneously; only the active node forwards to destinations
3. Rust agent on each node reports its stream health every 5 seconds
4. If primary node's stream health fails for > 10 seconds, Rust API promotes the backup

Add to `streams` table:
```sql
ALTER TABLE streams ADD COLUMN backup_media_node_id UUID REFERENCES media_nodes(id);
ALTER TABLE streams ADD COLUMN active_media_node_id  UUID REFERENCES media_nodes(id);
```

### Phase 5: API layer HA

The Rust API is already stateless. HA is achieved by:
- Running ≥ 2 API instances behind a load balancer
- Cloudflare proxies to both instances with health checks
- No sticky sessions (JWT is stateless)

No architecture changes required. Operational change only.

---

## 3. Secrets Management and KMS Envelope Encryption

### The problem

The MVP stores destination credentials (YouTube API keys, Facebook stream tokens, RTMP push credentials) in PostgreSQL. If the database is compromised, all destination credentials are exposed in plaintext.

This is unacceptable for enterprise customers who may use corporate broadcast accounts with significant reach.

Additionally, storing credentials as plaintext violates SOC 2 Trust Service Criteria (CC6.1) and is a blocker for any enterprise security review.

### What the MVP already has

- PostgreSQL RLS prevents cross-tenant reads
- Application-layer authorization prevents unauthorized API access
- TLS in transit

These protect against **network-level** and **application-level** attacks. They do not protect against:
- Database backup exposure
- Compromised database credentials
- Malicious DBA access
- Snapshot exfiltration

### Phase 5: Envelope encryption

Envelope encryption does not require running your own KMS. It requires:

1. A **master key** stored outside the database (in a KMS)
2. A **data encryption key (DEK)** generated per-secret, encrypted with the master key
3. The encrypted DEK + encrypted secret value stored in PostgreSQL

```
Secret value (plaintext)
        │
        ▼
AES-256-GCM encryption
        │
        ├── using: Data Encryption Key (DEK, random per secret)
        ▼
Encrypted secret value
        │
        stored in: destination_credentials.encrypted_value

DEK
        │
        ▼
AES-256-GCM encryption
        │
        ├── using: Master Key (stored in KMS, never touches DB)
        ▼
Encrypted DEK (key_ciphertext)
        │
        stored in: destination_credentials.key_ciphertext
```

To read a secret:
1. Fetch `key_ciphertext` from DB
2. Call KMS decrypt API → get DEK
3. Decrypt `encrypted_value` with DEK → plaintext

The master key **never leaves the KMS**. Even with full DB read access, an attacker cannot decrypt secrets without KMS access.

### KMS provider options

| Provider | Use when |
|----------|----------|
| Cloudflare Workers Secrets | Minimal infrastructure, secrets used only at the edge |
| HashiCorp Vault | Multi-cloud, need dynamic secrets, complex rotation |
| Azure Key Vault | Microsoft-centric enterprise customers |

**Recommended for MVP+1:** Cloudflare Workers Secrets for simplicity given Vultr + Cloudflare stack.

### Database schema change

```sql
ALTER TABLE destination_credentials
    ADD COLUMN encrypted_value   BYTEA   NOT NULL,
    ADD COLUMN key_ciphertext    BYTEA   NOT NULL,
    ADD COLUMN encryption_key_id TEXT    NOT NULL,  -- KMS key ARN or Vault path
    ADD COLUMN encrypted_at      TIMESTAMPTZ NOT NULL DEFAULT NOW();

-- Remove plaintext column after migration
ALTER TABLE destination_credentials DROP COLUMN credential_value;
```

### Key rotation

KMS keys should be rotated on a schedule (annually minimum, quarterly recommended). Envelope encryption makes rotation tractable:

1. Generate new master key version in KMS
2. For each `destination_credentials` row: decrypt DEK with old key, re-encrypt DEK with new key, update `key_ciphertext` and `encryption_key_id`
3. Deactivate old key version

This is a background job, not a user-facing operation.

### Rust implementation sketch

```rust
// In clippingtool-api/src/infrastructure/kms.rs
pub struct KmsClient { ... }

impl KmsClient {
    pub async fn encrypt_dek(&self, dek: &[u8]) -> Result<(Vec<u8>, String)>
    // Returns (key_ciphertext, key_id)

    pub async fn decrypt_dek(&self, key_ciphertext: &[u8], key_id: &str) -> Result<Vec<u8>>
    // Returns plaintext DEK
}

// In destinations service:
pub async fn store_credential(org_id: OrganizationId, value: &str) -> Result<()> {
    let dek = generate_random_dek();          // 32 random bytes
    let (key_ciphertext, key_id) = kms.encrypt_dek(&dek).await?;
    let encrypted_value = aes_gcm_encrypt(&dek, value.as_bytes())?;
    repo.insert_encrypted_credential(encrypted_value, key_ciphertext, key_id).await
}
```

---

## 4. SSO and SCIM Identity Federation

### The problem

Enterprise customers manage hundreds of employees through a corporate identity provider (IdP) such as Okta, Azure Active Directory, or Google Workspace. They expect:

- **Single Sign-On (SSO):** employees log in with their corporate credentials, not a separate password
- **SCIM provisioning:** when an employee joins or leaves the company, their ClippingTool access is automatically created or revoked
- **MFA enforcement:** the IdP enforces MFA; the application trusts it

Without SSO/SCIM, enterprise IT departments will not allow their broadcast teams to use ClippingTool.

### What the MVP already has

- JWT-based session management
- Role-based authorization (Owner, Administrator, Editor, Publisher)
- Organization membership model

The MVP's auth model is **compatible** with SSO/SCIM — no architectural rework required, only additions.

### Phase 6: SAML 2.0 / OIDC SSO

Support both protocols because enterprise IdPs vary:

| Protocol | Used by |
|----------|---------|
| SAML 2.0 | Okta (enterprise), Azure AD (legacy config), Ping |
| OIDC | Google Workspace, Okta (modern), Azure AD (modern), Auth0 |

**Recommended approach:** implement OIDC first (simpler), add SAML 2.0 for enterprise deals.

Database additions:

```sql
CREATE TABLE organization_sso_configs (
    id                  UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id     UUID        NOT NULL REFERENCES organizations(id),
    protocol            TEXT        NOT NULL CHECK (protocol IN ('oidc', 'saml2')),
    -- OIDC fields
    issuer_url          TEXT,
    client_id           TEXT,
    client_secret_ref   TEXT,        -- KMS reference, not plaintext
    -- SAML fields
    idp_metadata_url    TEXT,
    idp_entity_id       TEXT,
    sp_certificate_ref  TEXT,        -- KMS reference
    -- Common
    enabled             BOOLEAN     NOT NULL DEFAULT false,
    enforce_sso         BOOLEAN     NOT NULL DEFAULT false,  -- block password login
    attribute_mapping   JSONB       NOT NULL DEFAULT '{}',  -- IdP attr → ClippingTool field
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
```

SSO login flow (OIDC):

```
User visits /login
  │
  ├── Enters email
  │
  ├── Rust API looks up org by email domain
  │
  ├── If SSO configured and enforce_sso = true:
  │     Redirect to IdP authorization endpoint
  │
  ├── IdP authenticates user
  │
  ├── IdP redirects to /auth/callback?code=...
  │
  ├── Rust API exchanges code for ID token
  │
  ├── Validate ID token (issuer, audience, expiry, nonce)
  │
  ├── Map IdP user → ClippingTool user (by email)
  │
  ├── Create session / issue JWT
  │
  └── Redirect to dashboard
```

### Phase 6: SCIM 2.0 user provisioning

SCIM 2.0 allows IdPs to push user create/update/deactivate events to ClippingTool automatically.

Implement these SCIM endpoints under `/scim/v2/`:

```
POST   /scim/v2/Users              ← create user
GET    /scim/v2/Users/{id}         ← get user
PUT    /scim/v2/Users/{id}         ← replace user
PATCH  /scim/v2/Users/{id}         ← update user (soft delete: active=false)
DELETE /scim/v2/Users/{id}         ← deactivate user
GET    /scim/v2/Users?filter=...   ← search users

POST   /scim/v2/Groups             ← create group → maps to ClippingTool role
PATCH  /scim/v2/Groups/{id}        ← update group members
DELETE /scim/v2/Groups/{id}        ← remove group
```

SCIM endpoints are authenticated with a **long-lived bearer token** (not a user JWT) issued per SSO integration.

SCIM group → ClippingTool role mapping (configured per org):

```json
{
  "group_mappings": {
    "ClippingTool-Editors":    "editor",
    "ClippingTool-Publishers": "publisher",
    "ClippingTool-Admins":     "administrator"
  }
}
```

### Audit trail

All SSO and SCIM events must be written to `audit_logs`:

```
sso.login.success
sso.login.failed
scim.user.created
scim.user.deactivated
scim.group.updated
```

---

## 5. Distributed Tracing with OpenTelemetry

### The problem

The MVP uses structured logging (`tracing` crate) and Prometheus metrics. These answer:

- "What happened?" (logs)
- "How much?" (metrics)

They do **not** answer:

- "Why did this request take 4 seconds?" (latency breakdown across services)
- "Which MediaMTX node, which FFmpeg worker, and which R2 upload contributed to this clip export failure?"
- "What was the full request path from the browser to the final R2 write?"

In a three-plane distributed system, cross-plane correlation is impossible without distributed tracing.

### What the MVP already has

- `x-request-id` header injected at the API layer
- Structured `tracing` spans in Rust code
- Prometheus metrics on all three planes

The `x-request-id` is the **trace root** — it just needs to be propagated through Redis jobs and MediaMTX webhooks.

### Phase 5: OpenTelemetry instrumentation

**Standard:** W3C Trace Context (`traceparent` header) — compatible with all major observability backends.

#### 5.1 Rust API

Add to `Cargo.toml`:
```toml
opentelemetry = { version = "0.22", features = ["trace"] }
opentelemetry-otlp = { version = "0.15", features = ["grpc-tonic"] }
tracing-opentelemetry = "0.23"
```

Initialize in `main.rs`:
```rust
let tracer = opentelemetry_otlp::new_pipeline()
    .tracing()
    .with_exporter(opentelemetry_otlp::new_exporter().tonic())
    .install_batch(opentelemetry::runtime::Tokio)?;

let telemetry_layer = tracing_opentelemetry::layer().with_tracer(tracer);
```

Every Axum handler then produces a span automatically via the existing `tracing` instrumentation.

#### 5.2 Propagate trace context into Redis jobs

When enqueueing a job, serialize the current `traceparent` into the job payload:

```rust
// In clippingtool-types/src/jobs/mod.rs
pub struct JobEnvelope<T> {
    pub payload: T,
    pub traceparent: Option<String>,  // W3C trace context
    pub tracestate: Option<String>,
}
```

When the FFmpeg worker dequeues the job, it extracts `traceparent` and creates a child span:

```rust
let parent_cx = global::get_text_map_propagator(|prop| {
    prop.extract(&envelope.traceparent_map())
});
let span = tracer.start_with_context("process_clip_copy_job", &parent_cx);
```

This connects the browser request → API span → Redis job → FFmpeg worker span into a **single trace**.

#### 5.3 MediaMTX agent tracing

The Rust agent on each MediaMTX node reports events (stream start, stream end, recording segment written) to the API via webhook. Include `traceparent` in the webhook payload to connect media-plane events to control-plane traces.

#### 5.4 Observability backend

| Option | Recommended for |
|--------|----------------|
| Grafana Tempo | Self-hosted, integrates with Grafana + Prometheus |
| Jaeger | Self-hosted, simple setup |
| Honeycomb | SaaS, excellent UX, generous free tier |
| Datadog APM | SaaS, full-stack observability if already using Datadog |

**Recommended:** Grafana Tempo (already self-hosted with Prometheus/Grafana stack) or Honeycomb for the team-owned SaaS.

#### 5.5 Key traces to instrument

| Operation | Spans |
|-----------|-------|
| Clip export (copy) | API receive → quota check → Redis enqueue → worker dequeue → FFmpeg exec → R2 upload → webhook → API update |
| Clip export (transcode) | Same as above + decode → filter → encode spans |
| Stream assignment | API receive → node selection → MediaMTX API call → DB write |
| SSO login | Request → IdP redirect → callback → token validation → session creation |
| MediaMTX webhook | Webhook receive → segment DB write → R2 sync job enqueue |

---

## 6. Disaster Recovery and Compliance Posture

### The problem

The MVP describes backups and managed services but does not document:

- **How long does recovery actually take?** (RTO)
- **How much data can be lost?** (RPO)
- **Has the backup/restore been tested?** (most haven't)
- **What regulations apply?** (varies by customer geography and industry)
- **Is the system SOC 2 ready?** (required by most enterprise procurement)

### 6.1 Backup strategy

#### PostgreSQL

| What | How | Frequency | Retention |
|------|-----|-----------|-----------|
| Full backup | Managed provider (automated) | Daily | 30 days |
| WAL archiving | Managed provider (continuous) | Continuous | 7 days |
| Point-in-time recovery | Via WAL | Continuous | 7 days window |
| Offsite copy | pg_dump → R2 | Weekly | 1 year |

Restore test: **monthly, automated, against a staging environment**. Document the test result in the runbook.

#### Redis

| What | How | Frequency | Notes |
|------|-----|-----------|-------|
| RDB snapshot | Managed provider | Every 15 minutes | Jobs and cache only; application can tolerate loss |
| AOF log | Managed provider | Every second | For job durability |

Redis data is **not the source of truth** for any application state. The PostgreSQL backup is the critical path.

#### R2 (Cloudflare)

Cloudflare R2 provides **11 nines of object durability** by default. However:

- Enable **versioning** on the production bucket so accidental deletes are recoverable
- For critical exported clips, consider **cross-region replication** to a second R2 bucket (Phase 6)

#### NVMe (MediaMTX nodes)

The NVMe rolling buffer is **hot/temporary storage**. It is not backed up. Recovery from NVMe loss means:

- DVR for the lost window is unavailable
- Segments already synced to R2 are intact
- Minimize this window by running the R2 sync job every 5 minutes for completed segments

### 6.2 Tested recovery procedures

Each runbook in `clippingtool-docs/runbooks/` must have a **"Recovery time estimate"** section with a measured time, not an assumption.

| Failure scenario | Recovery procedure | Target RTO | Tested? |
|------------------|--------------------|-----------|---------|
| Rust API instance failure | Load balancer routes to remaining instance | < 10 seconds | ✓ |
| All API instances down | Restart via systemd / container restart | < 2 minutes | must test |
| PostgreSQL primary failure | Managed failover to replica | < 60 seconds | must test |
| Redis failure | Managed failover, jobs requeued | < 30 seconds | must test |
| MediaMTX node failure | Streams on node disconnect; reassign to new node | < 5 minutes | must test |
| R2 outage | Read from NVMe cache if within DVR window | n/a (R2 SLA) | — |
| Full datacenter loss | Fail over to second cloud region | Phase 7 | — |

### 6.3 SOC 2 readiness

SOC 2 Type II certification requires demonstrating controls over a 6-12 month observation period. The following controls are **already present** in the MVP architecture:

| SOC 2 Criteria | MVP control |
|----------------|-------------|
| CC6.1 — Logical access controls | JWT, RBAC, PostgreSQL RLS |
| CC6.2 — New user access | Organization membership with role assignment |
| CC6.3 — User access removal | User deactivation endpoint |
| CC7.1 — System monitoring | Prometheus metrics, structured logs |
| CC8.1 — Change management | Git history, deployment runbooks |
| A1.1 — Availability monitoring | Health check endpoints on all services |

The following controls require **Phase 5-6 work**:

| SOC 2 Criteria | Required work |
|----------------|--------------|
| CC6.1 — Encryption at rest for credentials | KMS envelope encryption (Section 3) |
| CC6.7 — Transmission encryption | Already done (TLS); document it |
| CC7.2 — Security event alerting | Add alert rules to Prometheus/Grafana |
| CC9.2 — Vendor/subprocessor management | Document Cloudflare, Vultr, Supabase, Upstash |
| A1.2 — Recovery testing | Monthly restore tests (Section 6.2) |
| PI1.1 — Data retention and deletion | Implement org data deletion workflow |

### 6.4 Data residency

Enterprise customers in the EU (GDPR) and certain regulated industries may require that their data does not leave a specific geographic region.

Current posture:
- Cloudflare R2 can be configured to a specific region (EU by default stores in EU, US in US)
- PostgreSQL and Redis: depends on managed provider region selection
- MediaMTX nodes: physical location determined by provider region

Phase 6 work for data residency:
1. Document the default data regions for each component in the DPA (Data Processing Agreement)
2. Allow enterprise orgs to specify their data region at account creation
3. Ensure R2 bucket is created in the correct region per org
4. Ensure DB and Redis are provisioned in the same region

### 6.5 Audit log retention

All `audit_logs` entries must be retained for a minimum of **1 year** (SOC 2) and **7 years** for customers in regulated industries.

Implement a tiered retention policy:

```
0-90 days:    PostgreSQL (hot, queryable via API)
90 days-1 yr: PostgreSQL partitioned table (warm, queryable)
1 yr+:        Export to R2 as compressed JSONL (cold, archival)
```

---

## Phase Roadmap Summary

| Phase | Capabilities |
|-------|-------------|
| **MVP (Phase 1-4)** | Baseline architecture, multi-tenant isolation, live streaming, clipping, role-based access |
| **Phase 5** | Per-tenant quotas, PostgreSQL/Redis HA with tested RTO, MediaMTX primary/backup inputs, KMS envelope encryption, OpenTelemetry tracing, backup restore tests |
| **Phase 6** | SSO (OIDC), SCIM provisioning, SAML 2.0, dedicated node pools per plan tier, cross-region R2 replication, data residency controls |
| **Phase 7** | SOC 2 Type II observation period, multi-region DR, GPU transcode workers, advanced billing quotas, compliance reporting dashboard |

---

## Dependency Map

```
KMS (Section 3)
  └── required before: SOC 2 CC6.1, destination credential storage hardening

OpenTelemetry (Section 5)
  └── required before: meaningful SLA measurement, RTO validation

HA Topology (Section 2)
  └── required before: SLA commitments to enterprise customers

Per-Tenant Quotas (Section 1)
  └── required before: opening to high-volume tenants on shared infrastructure

SSO/SCIM (Section 4)
  └── required before: enterprise customer procurement approval

DR Testing (Section 6)
  └── required before: SOC 2 Type II audit observation period begins
```

---

*This document is reviewed quarterly. Each phase completion should be tracked as a milestone in the project management system and reflected in the PRD version history.*
