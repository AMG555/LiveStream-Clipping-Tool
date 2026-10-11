# clippingtool-infra

Infrastructure, local development stack, deployment tooling, and Terraform for the
ClippingTool platform.

---

## ⚡ Start here

```bash
# 1. Clone all repos as siblings
git clone https://github.com/yourorg/clippingtool-infra
cd clippingtool-infra
git clone https://github.com/yourorg/clippingtool-api    ../clippingtool-api
git clone https://github.com/yourorg/clippingtool-worker ../clippingtool-worker
git clone https://github.com/yourorg/clippingtool-media-node ../clippingtool-media-node
git clone https://github.com/yourorg/clippingtool-web    ../clippingtool-web

# 2. Configure environment (fill in secrets)
cp .env.example .env
# AUTH_DEV_BYPASS=true is pre-set for local dev — no Supabase account needed

# 3. Start the minimal dev stack
make dev-minimal

# 4. Verify everything is working
make smoke-test

# 5. Follow the first-stream walkthrough
# → clippingtool-docs/runbooks/RUNBOOK-first-stream.md
```

**Time to first stream: ~15 minutes** (mostly Docker build time).

---

## Two dev stacks

| Command | What starts | When to use |
|---|---|---|
| `make dev-minimal` | API + DB + Redis + MediaMTX + **1 worker** | First setup, daily development |
| `make dev` | Above + **3 separate worker pools** + observability-ready | Testing pool behavior, benchmarking |

For most work, use `dev-minimal`. It's faster to start and uses less RAM.

---

## Directory layout

All ClippingTool repos must be cloned as siblings in the same parent directory:

```
~/projects/
  clippingtool-infra/        ← you are here
  clippingtool-api/          ← Rust control plane
  clippingtool-web/          ← SvelteKit frontend
  clippingtool-worker/       ← FFmpeg processing workers
  clippingtool-media-node/   ← MediaMTX monitoring agent
  clippingtool-types/        ← shared Rust types (optional)
  clippingtool-docs/         ← architecture, ADRs, runbooks
```

The Docker Compose files use `../clippingtool-api` relative paths as build contexts.
If a repo is missing, that service won't build — clone all repos before starting.

---

## Prerequisites

| Tool | Version | Install |
|---|---|---|
| Docker | 24+ | https://docs.docker.com/get-docker/ |
| Docker Compose v2 | Included | with Docker Desktop |
| make | Any | `brew install make` / `apt install make` |
| curl + jq | Any | for smoke tests and runbooks |
| OBS Studio | Any | for pushing RTMP (optional, ffmpeg works too) |

---

## Available commands

```
make help              Show all commands

── START HERE ──────────────────────────────────────────────────────
make dev-minimal       Minimal stack (fastest start)
make smoke-test        Verify core loop is working
make status            Show health of all services

── Full stack ──────────────────────────────────────────────────────
make dev               Full stack (3 worker pools)
make dev-stop          Stop all containers
make dev-clean         Stop + remove all volumes (fresh start)
make logs              Follow all service logs
make ps                Show container status
make observability     Add Prometheus + Grafana

── Build ───────────────────────────────────────────────────────────
make build-api         Build Rust API image
make build-worker      Build FFmpeg worker image
make build-agent       Build media agent image

── Database ────────────────────────────────────────────────────────
make migrate           Run pending migrations (local)
make migrate-production  Run migrations against production Supabase
make db-shell          Open psql shell
make db-reset          Drop + recreate database (destructive)

── Quality ─────────────────────────────────────────────────────────
make test-api          Run Rust API unit tests
make lint-api          Clippy + fmt check

── Queue inspection ────────────────────────────────────────────────
make queue-stats       Show Redis queue depths
make redis-cli         Open Redis CLI

── Production ──────────────────────────────────────────────────────
make deploy-api           Deploy API to production server
make deploy-media-node    Deploy media agent to a node
make deploy-worker        Deploy FFmpeg worker
make health-production    Check production service health

── MVP provisioning (Vultr Mumbai) ────────────────────────────────
make provision-worker     SSH-provision a new FFmpeg worker
make provision-media-node SSH-provision a new media node
make bench-worker         Benchmark FFmpeg copy/transcode capacity
make bench-media-node     Benchmark MediaMTX stream capacity

── Terraform ───────────────────────────────────────────────────────
make mvp-plan             terraform plan — Vultr Mumbai MVP env
make mvp-apply            terraform apply — Vultr Mumbai MVP env
```

---

## Services in the local stack

| Service | Port | Purpose |
|---|---|---|
| PostgreSQL | 5432 | Database (replaces Supabase in local dev) |
| Redis | 6379 | Job queues + cache (replaces Upstash in local dev) |
| Rust API | 8080 | Control plane |
| MediaMTX | 1935 (RTMP), 8888 (HLS), 9997 (API) | Live media ingest + playback |
| Media agent | 9998 (metrics) | Node monitoring + segment reporting |
| FFmpeg worker | — | Processing jobs (no inbound port) |

---

## Production infrastructure — MVP (Vultr Mumbai, ~$96–136/month)

The locked MVP deployment uses **Vultr Mumbai** for compute:

| Server | Plan | vCPU | RAM | NVMe | Cost |
|---|---|---|---|---|---|
| media-node-01 | vc2-4c-8gb | 4 | 8 GB | 160 GB | ~$48/mo |
| worker-01 | vc2-4c-8gb | 4 | 8 GB | 160 GB | ~$48/mo |
| Supabase | Starter / Pro | — | — | — | $0–25/mo |
| Upstash | Pay-per-use | — | — | — | ~$0–5/mo |
| Cloudflare | R2 + Pages + CDN | — | — | — | ~$0–10/mo |

**Provision a new server:**
```bash
export PROVISION_HOST=<server-ip>   # root login for fresh Vultr instance

make provision-media-node    # installs Docker, NVMe, MediaMTX, agent
make provision-worker        # installs Docker, FFmpeg, worker service
```

**Or use Terraform:**
```bash
cd terraform/environments/mvp-vultr
cp terraform.tfvars.example terraform.tfvars
# fill in vultr_api_key and ssh_key_fingerprint
make mvp-plan     # preview changes
make mvp-apply    # create infrastructure
```

**Benchmark before setting capacity targets:**
```bash
export PROVISION_HOST=<worker-ip>
make bench-worker         # measures copy/transcode/thumbnail concurrency

export PROVISION_HOST=<media-node-ip>
make bench-media-node     # measures stream ingest + NVMe write throughput
```

See [clippingtool-docs/servers/processing/MVP-GUIDE.md](../clippingtool-docs/servers/processing/MVP-GUIDE.md)
for the full step-by-step guide.

---

## Deploying to production

```bash
export DEPLOY_HOST_API=<api-server-ip>
export DEPLOY_HOST_MEDIA=<media-server-ip>
export DEPLOY_HOST_WORKER=<worker-server-ip>

make deploy-api VERSION=$(git rev-parse --short HEAD)
make deploy-media-node VERSION=$(git rev-parse --short HEAD)
make deploy-worker VERSION=$(git rev-parse --short HEAD)
```

See the runbooks for step-by-step instructions:

- [First stream walkthrough](../clippingtool-docs/runbooks/RUNBOOK-first-stream.md) ← **start here**
- [Deploy API](../clippingtool-docs/runbooks/RUNBOOK-deploy-api.md)
- [Add a media node](../clippingtool-docs/runbooks/RUNBOOK-add-media-node.md)
- [Add an FFmpeg worker](../clippingtool-docs/runbooks/RUNBOOK-add-ffmpeg-worker.md)
- [Drain a media node](../clippingtool-docs/runbooks/RUNBOOK-drain-media-node.md)

---

## Terraform

Infrastructure-as-code for Vultr, Hetzner, and AWS.
See [`terraform/README.md`](terraform/README.md).

```
terraform/
├── environments/
│   ├── mvp-vultr/        ← Start here — Vultr Mumbai MVP (1 media + 1 worker)
│   ├── staging/          ← Staging environment
│   └── production/       ← Production (Hetzner dedicated)
├── modules/              ← Reusable modules (worker, media-node, api-server, ...)
└── providers/
    ├── vultr/            ← Vultr Cloud Compute configs
    ├── hetzner/          ← Hetzner dedicated server configs
    └── aws/              ← AWS RDS + ElastiCache configs
```

**Not needed for Phase 1** — `make provision-worker` / `make provision-media-node`
are simpler for 1–3 servers. Terraform becomes valuable at 5+ servers.
