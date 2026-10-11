# ADR-001: Polyrepo structure over monorepo

**Date:** 2025-01-15
**Status:** Accepted

---

## Context

ClippingTool consists of five independently deployable components:
- A SvelteKit frontend (Cloudflare Pages)
- A Rust/Axum API (dedicated VPS)
- MediaMTX nodes (dedicated bare-metal servers)
- FFmpeg processing workers (dedicated VPS)
- Terraform/Docker infrastructure

Each component has a separate deployment target, separate hardware requirements, separate scaling
cadence, and potentially a separate team owner.

The question is: should all components live in a single Git repository (monorepo) or in separate
repositories (polyrepo)?

---

## Decision

Use a **polyrepo** structure with one Git repository per deployment target, plus shared repos for
documentation and infrastructure:

```
clippingtool-types       — shared Rust crate (internal dependency, no deployment)
clippingtool-api         — Rust control plane
clippingtool-web         — SvelteKit frontend
clippingtool-media-node  — MediaMTX + Rust agent
clippingtool-worker      — FFmpeg workers
clippingtool-infra       — Terraform, Docker Compose, scripts
clippingtool-docs        — Architecture, ADRs, runbooks, OpenAPI
```

---

## Consequences

**What becomes easier:**
- Deploying one component without touching others (push to `clippingtool-api` only deploys the API)
- Per-repo CI/CD pipelines with no path filtering or build fan-out complexity
- Separate access control per repo (media node team cannot see API secrets)
- Independent release cadences per component
- Cleaner git history per component (no noise from unrelated changes)

**What becomes harder:**
- Atomic changes that span multiple repos (require coordinated PRs)
- New developer onboarding (must clone multiple repos)
- Finding shared code (requires the `clippingtool-types` crate discipline)

**Mitigations for the harder parts:**
- `clippingtool-types` crate eliminates schema drift across Rust repos
- `clippingtool-infra` Docker Compose provides a single `make dev` for local stack
- `clippingtool-docs` is the single navigation point for all other repos
- `INTERFACES.md` in every repo documents cross-repo contracts explicitly

---

## Alternatives considered

### Monorepo (Turborepo + Cargo workspaces)

**Pros:**
- Atomic cross-cutting PRs
- Single CI pipeline
- Shared ADRs and docs naturally co-located

**Cons:**
- Path filtering required in CI to avoid deploying all services on every commit
- Turborepo and Cargo workspace configuration adds tooling overhead
- Cannot restrict access to specific parts (e.g. hiding API secrets from media node team)
- Noisy git history: a CSS change shows up in the commit log of a Rust deployment

**Rejected because:**
The deployment targets are dedicated physical servers with independent CI/CD. The operational
benefit of separate repos (clean deploy, separate access control, no path filtering) outweighs
the coordination cost for this team size and architecture.

At 50+ engineers with full-time DevOps, a monorepo would be worth reconsidering.
