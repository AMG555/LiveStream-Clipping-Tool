# ClippingTool — Documentation

This is the single source of truth for the entire ClippingTool platform. Every developer
onboarding to **any** service in the polyrepo starts here.

## How to navigate

| You want to... | Go to |
|---|---|
| **New developer — set up local environment** | [`architecture/DEVELOPER-SETUP.md`](architecture/DEVELOPER-SETUP.md) |
| **Deploy MVP to Vultr Mumbai** | [`servers/processing/MVP-GUIDE.md`](servers/processing/MVP-GUIDE.md) |
| Understand the full production architecture | [`architecture/PRODUCTION-ARCHITECTURE.md`](architecture/PRODUCTION-ARCHITECTURE.md) |
| Understand the system architecture (original) | [`architecture/ARCHITECTURE.md`](architecture/ARCHITECTURE.md) |
| Understand the database schema | [`architecture/ERD.md`](architecture/ERD.md) |
| Understand component responsibilities | [`architecture/COMPONENTS.md`](architecture/COMPONENTS.md) |
| Plan enterprise capabilities (HA, KMS, SSO, OTel, DR) | [`architecture/ENTERPRISE-READINESS.md`](architecture/ENTERPRISE-READINESS.md) |
| Understand why a decision was made | [`adr/`](adr/) |
| Operate or provision a server | [`runbooks/`](runbooks/) |
| Find the API contract | [`api/openapi.yaml`](api/openapi.yaml) |
| Report a vulnerability | [`security/SECURITY.md`](security/SECURITY.md) |
| Understand the attack surface | [`security/THREAT-MODEL.md`](security/THREAT-MODEL.md) |
| All server docs (capacity, deployment, ops) | [`servers/README.md`](servers/README.md) |
| DPDP Act compliance progress and data retention | [`compliance/README.md`](compliance/README.md) |

## Repository map

| Repo | Role | Deployed to |
|---|---|---|
| `clippingtool-types` | Shared Rust crate — job schemas, ID types, API envelope | Internal crate dependency |
| `clippingtool-api` | Rust/Axum control plane — stateless, multi-tenant | Dedicated VPS ×2+ |
| `clippingtool-web` | SvelteKit frontend | Cloudflare Pages |
| `clippingtool-media-node` | MediaMTX live media + Rust monitoring agent | Bare-metal ×3+ |
| `clippingtool-worker` | FFmpeg processing workers — Redis consumer | Dedicated VPS ×2+ |
| `clippingtool-infra` | Terraform, Docker Compose, provisioning scripts | Dev machines / CI |
| `clippingtool-docs` | This repo | GitHub Pages / internal wiki |

## ADR index

| ADR | Decision |
|---|---|
| [ADR-001](adr/ADR-001-polyrepo-structure.md) | Polyrepo vs monorepo |
| [ADR-002](adr/ADR-002-rust-axum-control-plane.md) | Rust + Axum for control plane |
| [ADR-003](adr/ADR-003-mediamtx-media-plane.md) | MediaMTX for live media |
| [ADR-004](adr/ADR-004-ffmpeg-processing.md) | FFmpeg worker pool |
| [ADR-005](adr/ADR-005-cloudflare-r2-storage.md) | Cloudflare R2 for durable media |
| [ADR-006](adr/ADR-006-no-kubernetes-mvp.md) | No Kubernetes at MVP |
| [ADR-007](adr/ADR-007-sso-scim-identity-federation.md) | SSO (OIDC/SAML 2.0) + SCIM provisioning |
| [ADR-008](adr/ADR-008-kms-secrets-envelope-encryption.md) | KMS envelope encryption for stored secrets |
| [ADR-009](adr/ADR-009-opentelemetry-distributed-tracing.md) | OpenTelemetry distributed tracing |
| [ADR-010](adr/ADR-010-clerk-auth-provider.md) | ~~Clerk as managed auth provider~~ (**Superseded by ADR-016**) |
| [ADR-011](adr/ADR-011-media-orchestrator.md) | Media Orchestrator architecture and boundary |
| [ADR-012](adr/ADR-012-event-bus.md) | In-process event bus (Tokio broadcast) |
| [ADR-013](adr/ADR-013-worker-pool-specialization.md) | Worker pool specialization and independent scaling axes |
| [ADR-014](adr/ADR-014-mediamtx-vs-antmedia-cost.md) | MediaMTX as the sole media server (MIT, $0 license) |
| [ADR-015](adr/ADR-015-segment-ingestion-worker-api.md) | Recording segment ingestion + worker registration APIs |
| [ADR-016](adr/ADR-016-supabase-auth-migration.md) | Supabase Auth replaces Clerk |
| [ADR-017](adr/ADR-017-global-multi-region.md) | Global multi-region media and processing cluster orchestration |
| [ADR-018](adr/ADR-018-phased-build-strategy.md) | Solo engineer + AI phased build strategy |
| [ADR-019](adr/ADR-019-clip-architecture.md) | Clip architecture — five modes, copy-first, wall-clock segment resolution |
| [ADR-020](adr/ADR-020-dashboard-aggregation.md) | Dashboard statistics aggregation strategy |

## Runbook index

| Runbook | When to use |
|---|---|
| [First stream end-to-end](runbooks/RUNBOOK-first-stream.md) | Verify a fresh deployment: ingest → record → clip |
| [Add media node](runbooks/RUNBOOK-add-media-node.md) | Provisioning a new MediaMTX server |
| [Add FFmpeg worker](runbooks/RUNBOOK-add-ffmpeg-worker.md) | Provisioning a new worker server |
| [Drain media node](runbooks/RUNBOOK-drain-media-node.md) | Pre-maintenance node drain |
| [Drain FFmpeg worker](runbooks/RUNBOOK-drain-ffmpeg-worker.md) | Pre-maintenance worker drain |
| [Database backup/restore](runbooks/RUNBOOK-database-backup-restore.md) | PostgreSQL backup and recovery |
| [Incident response](runbooks/RUNBOOK-incident-response.md) | On-call response procedure |
| [Deploy API](runbooks/RUNBOOK-deploy-api.md) | Deploying a new API version |

## Contributing to docs

- ADRs: use the template in `adr/ADR-001-polyrepo-structure.md` as a reference
- Runbooks: use imperative present tense ("Run", "Check", "Verify") — not past tense
- Architecture: update `ERD.md` whenever a migration adds or removes tables
- OpenAPI: keep `api/openapi.yaml` in sync with route changes in `clippingtool-api`

## Local preview

```bash
# Requires: Node.js
npx serve .
```
