# ADR-006: No Kubernetes at MVP

**Date:** 2025-01-15
**Status:** Accepted

---

## Context

The platform consists of independently scalable components:
- Rust API (×2+ VPS instances)
- MediaMTX nodes (×3+ bare-metal)
- FFmpeg workers (×2+ VPS instances)
- PostgreSQL (managed)
- Redis (managed)

All components must scale independently. The question is: should we use Kubernetes to
orchestrate container scheduling across these components?

---

## Decision

Do **not** deploy Kubernetes at MVP.

Use instead:
- **Docker** containers on each server (managed by systemd or Docker Compose)
- **systemd** for process management on media nodes and workers
- **Terraform** for server provisioning
- **Provisioning scripts** for initial server setup
- **Redis queues** for work distribution across workers
- Manual or scripted horizontal scaling (provision a new server, run a provisioning script)

---

## Consequences

**What becomes easier:**
- Developer onboarding: `make dev` starts the full local stack with Docker Compose
- Debugging: SSH into a server, read structured logs, inspect processes — no container orchestrator
  abstraction layer between the engineer and the problem
- MediaMTX bare-metal deployment: K8s cannot guarantee NVMe locality for recording performance
- Operational cost: no Kubernetes control plane infrastructure to run and maintain
- Predictable performance: dedicated servers have no noisy-neighbor scheduling issues
- Faster MVP delivery: no Helm charts, no RBAC policies, no ingress controllers to configure

**What becomes harder:**
- Adding a new server requires running a provisioning script manually (not automatic scheduling)
- No automatic pod rescheduling if a server fails (handled by MediaMTX/worker lifecycle and
  Redis job retry instead)
- Container image updates require SSH or a simple CI/CD push script (not `kubectl rollout`)

**Why the architecture doesn't need Kubernetes:**

The system is already distributed at the level that matters:

| Concern | How it is handled |
|---|---|
| API scaling | Multiple stateless instances behind Cloudflare load balancer |
| Processing scaling | Add FFmpeg workers → Redis distributes jobs automatically |
| Media scaling | Add MediaMTX nodes → Rust scheduler assigns new channels |
| Storage | Managed PostgreSQL + managed Redis + Cloudflare R2 |
| Live channel HA | Draining protocol prevents disruption during maintenance |
| Job reliability | Redis queue with retries and dead-letter handling |

None of these require Kubernetes. Kubernetes solves problems we don't have yet.

---

## When to reconsider

Revisit this decision when **any** of the following are true:

- The team has a dedicated DevOps/SRE function and Kubernetes expertise
- Server count exceeds ~20 and manual provisioning becomes a bottleneck
- Multiple geographic regions with complex traffic routing are required
- Auto-scaling based on real-time metrics (not manual provisioning) is a product requirement
- A compliance or security requirement mandates workload isolation at the pod level

---

## Alternatives considered

### Kubernetes (EKS, GKE, or self-hosted)

**Pros:**
- Automatic pod rescheduling on node failure
- Declarative workload management
- Rich ecosystem (Helm, Argo CD, Prometheus Operator)
- Horizontal pod autoscaling

**Cons:**
- Kubernetes control plane requires 3+ nodes to be HA (additional cost + complexity)
- MediaMTX recording requires NVMe locality — K8s pod scheduling cannot guarantee this
  without StatefulSets + local persistent volumes, which are notoriously complex to manage
- Learning curve: ingress controllers, RBAC, network policies, PodDisruptionBudgets all
  require expertise to configure correctly
- Debugging becomes: SSH → kubectl → pod logs → container — vs. just: SSH → systemctl logs
- Operational overhead for a small team is disproportionate to the benefits at this scale

**Rejected because:** The operational complexity cost exceeds the benefit for the current team
size and server count. The architecture already achieves the core Kubernetes goals
(independent scaling, stateless API, queue-based work distribution) without it.

### Docker Swarm

**Pros:** Simpler than Kubernetes, native Docker integration

**Cons:**
- Less mature ecosystem than Kubernetes for monitoring and gitops
- Swarm does not solve the NVMe locality problem for MediaMTX
- Limited adoption means less community support and fewer integrations

**Rejected because:** If container orchestration is eventually needed, the team would migrate
to Kubernetes (industry standard) rather than Swarm. Introducing Swarm now creates a migration
path that goes nowhere useful.

### Nomad (HashiCorp)

**Pros:** Simpler than Kubernetes, supports non-container workloads, good for bare-metal

**Cons:**
- Less community adoption than Kubernetes
- Adds a HashiCorp toolchain dependency (already using Terraform; adding Nomad + Consul
  increases operational surface)
- Does not solve the core problem (NVMe locality for MediaMTX)

**Rejected because:** Adding Nomad introduces orchestration complexity without solving the
fundamental MediaMTX bare-metal storage requirement.
