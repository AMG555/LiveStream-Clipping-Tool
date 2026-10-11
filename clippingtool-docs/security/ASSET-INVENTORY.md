# Asset Inventory

**Classification:** INTERNAL — CONFIDENTIAL  
**Owner:** Engineering Lead  
**Last updated:** 2025-Q3  
**Review cadence:** Monthly (update version), Quarterly (full review)

> Knowing what exists is the prerequisite for securing it.
> If an asset is not in this inventory, it should not exist in production.

---

## Compute assets

| Asset | Environment | Provider | Purpose | Public? | Criticality | Current version |
|-------|-------------|----------|---------|---------|-------------|-----------------|
| API server × 2 | Production | Vultr (vc2-2c-4gb) | Rust/Axum control plane | Via Cloudflare only | Critical | — |
| MediaMTX node × 1 (MVP) | Production | Vultr Mumbai (vc2-4c-8gb) | RTMP & SRT ingest, HLS, DVR, VPC segment read | 1935, 8890, 8888 public; 8085 VPC | Critical | — |
| FFmpeg worker × 1 (MVP) | Production | Vultr Mumbai (vc2-4c-8gb) | Video processing | No public ports | High | — |
| API server × 1 | Staging | Vultr (vc2-2c-4gb) | Staging environment | Via Cloudflare | High | — |
| MediaMTX node × 1 | Staging | Vultr (vc2-4c-8gb) | Staging media | Restricted | High | — |

---

## Managed services

| Service | Environment | Provider | Purpose | Public? | Criticality |
|---------|-------------|----------|---------|---------|-------------|
| PostgreSQL | Production | Supabase (port 5432) | Application database | No (private network) | Critical |
| Redis | Production | Upstash (TCP rediss://) | Job queue + cache | No (private network) | High |
| Supabase Auth | Production | Supabase | User authentication | Yes (Supabase-managed) | Critical |
| R2 | Production | Cloudflare | Media object storage | No (private bucket) | Critical |
| Cloudflare Pages | Production | Cloudflare | Frontend hosting | Yes | High |
| Cloudflare WAF | Production | Cloudflare | API protection | Yes (edge) | Critical |
| PostgreSQL | Staging | Supabase (port 5432) | Staging database | No | Medium |
| Redis | Staging | Upstash (TCP rediss://) | Staging queue | No | Medium |

---

## Software components

| Component | Used in | Version (prod) | CVE monitoring | Update process |
|-----------|---------|----------------|----------------|----------------|
| MediaMTX | Media nodes | — | GitHub releases | VULNERABILITY-MANAGEMENT.md |
| FFmpeg | FFmpeg workers | — | ffmpeg.org/security.html | VULNERABILITY-MANAGEMENT.md |
| Rust toolchain | API + worker build | — | RustSec | VULNERABILITY-MANAGEMENT.md |
| SQLx | clippingtool-api | — | cargo audit | CI |
| Axum | clippingtool-api | — | cargo audit | CI |
| Ubuntu LTS | All servers | — | Ubuntu USN | Monthly patching |
| Docker CE | All servers | — | Docker CVE | Monthly patching |
| Node.js | clippingtool-web build | — | npm audit | CI |
| SvelteKit | clippingtool-web | — | npm audit | CI |

---

## Credentials and secrets inventory

> **Never write actual secret values here. This is a metadata inventory only.**

| Secret | Purpose | Owner | Created | Last rotated | Rotation cadence | Where stored |
|--------|---------|-------|---------|--------------|-----------------|--------------|
| `SUPABASE_AUTH_JWKS_URL` | Supabase JWKS endpoint | Engineering | — | — | On key rotation event | Secrets manager |
| `SUPABASE_SERVICE_ROLE_KEY` | Supabase admin operations | Engineering | — | — | On compromise or quarterly | Secrets manager |
| `DATABASE_URL` (app role) | Postgres runtime queries | Engineering | — | — | Quarterly | Secrets manager |
| `SUPERUSER_DATABASE_URL` | Postgres migrations | Engineering | — | — | Quarterly | Secrets manager |
| `REDIS_URL` | Redis job queue | Engineering | — | — | Quarterly | Secrets manager |
| `R2_ACCESS_KEY_ID` | R2 read/write | Engineering | — | — | Quarterly | Secrets manager |
| `R2_SECRET_ACCESS_KEY` | R2 HMAC signing | Engineering | — | — | Quarterly | Secrets manager |
| `MEDIAMTX_API_TOKEN` | MediaMTX orchestration | Engineering | — | — | Quarterly | Secrets manager |
| Node registration tokens | Worker + node registration | Engineering | — | — | Per node | Secrets manager |
| Social OAuth secrets | YouTube/Facebook API | Engineering | — | — | Per application | Secrets manager |
| Stripe secret key | Billing | Engineering | — | — | On compromise | Secrets manager |
| Cloudflare R2 API token | R2 management | Engineering | — | — | Quarterly | Secrets manager |
| Cloudflare DNS API token | DNS management | Engineering | — | — | Quarterly | Secrets manager |
| GitHub Actions deploy token | CI/CD | Engineering | — | — | Quarterly (or OIDC) | GitHub Secrets |

---

## Network assets

| Asset | Type | Exposure | Managed by |
|-------|------|---------|------------|
| `app.clippingtool.com` | Frontend (CNAME to Pages) | Public | Cloudflare DNS |
| `api.clippingtool.com` | API origin | Public via WAF | Cloudflare DNS |
| `ingest.clippingtool.com` | RTMP ingest endpoint | Public (1935) | Cloudflare DNS |
| Vultr private network (Mumbai) | Server-to-server | Private | Vultr |
| Cloudflare R2 bucket: `clippingtool-dvr-prod` | Object storage (DVR archive) | Private | Cloudflare |
| Cloudflare R2 bucket: `clippingtool-clips-prod` | Object storage (Clips/Assets) | Private | Cloudflare |
| Cloudflare R2 bucket: `clippingtool-dvr-staging` | Object storage (DVR staging) | Private | Cloudflare |
| Cloudflare R2 bucket: `clippingtool-clips-staging` | Object storage (Clips staging) | Private | Cloudflare |

---

## R2 bucket structure

```
clippingtool-dvr-prod/
└── dvr/{tenant_id}/{stream_id}/{YYYY}/{MM}/{DD}/{HH}/
    ├── {epoch}_{sequence}.ts     — 4s keyframe-aligned segments
    └── MANIFEST.json             — hourly sealed manifest

clippingtool-clips-prod/
└── org/{organization-uuid}/
    ├── assets/                   — uploaded source media & logos
    ├── clips/                    — finished processed clips (.mp4)
    ├── review/                   — 360p instant review proxies
    └── thumbnails/               — clip thumbnails (.jpg)

# Naming principle: deterministic DVR hierarchy; UUID-based clip paths
```

---

## Data classification

| Data type | Classification | Where stored | Encryption | Retention |
|-----------|---------------|--------------|-----------|-----------|
| User email addresses | Sensitive | PostgreSQL `users` | At rest (managed DB) | Until account deletion |
| Stream credentials (RTMP keys) | Secret | PostgreSQL `stream_credentials` | At rest (managed DB) | Until stream deletion |
| Destination credentials (OAuth tokens) | Secret | PostgreSQL `destination_credentials` | AES-256-GCM (ADR-008) | Until destination deletion |
| Video recordings | Customer data | R2 + NVMe | R2: server-side; NVMe: unencrypted | Per DVR policy |
| Processed clips | Customer data | R2 | R2: server-side | Until clip deletion |
| Audit logs | Compliance | PostgreSQL `audit_logs` | At rest (managed DB) | Minimum 90 days |
| IP addresses (consent) | Sensitive | PostgreSQL `consent_records` | At rest (managed DB) | Per DPDP retention policy |

---

## Disaster recovery targets

| Asset | RPO | RTO | Recovery method |
|-------|-----|-----|-----------------|
| PostgreSQL | 15 minutes (PITR) | < 1 hour | Restore from managed DB backup |
| R2 media | N/A (durable) | Immediate | R2 is always available |
| NVMe DVR data | Best-effort (not replicated) | N/A | R2-archived segments safe; live NVMe is hot cache |
| API servers | 0 (stateless) | < 15 minutes | Re-provision from Docker image + config |
| MediaMTX nodes | Best-effort | < 1 hour | Re-provision from RUNBOOK-add-media-node.md |
| FFmpeg workers | 0 (stateless) | < 15 minutes | Re-provision from Docker image |
| Configuration (IaC) | 0 (in Git) | Immediate | Git pull + deploy |

---

## Compliance and regulatory context

| Framework | Status | Notes |
|-----------|--------|-------|
| DPDP Act, 2023 (India) | In progress | See `compliance/DPDP_PROGRESS.md` |
| OWASP ASVS 5.0 | P0 baseline | See `security/P0-SECURITY-CHECKLIST.md` |
| SOC 2 | Future (P2) | Required if enterprise customers request |
| ISO 27001 | Future (P2) | Required if enterprise customers request |
| GDPR | Monitor | If EU customers onboarded |

---

*This document must be updated whenever assets are added, removed, or modified.*
*Quarterly review: verify all entries are current and accurate.*
