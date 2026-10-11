# ClippingTool — Server Documentation

This folder contains deployment, configuration, capacity planning, and operational
documentation for every server role in the ClippingTool infrastructure.

## Folder structure

```
servers/
├── README.md                        ← This file
│
├── control-plane/                   ← Rust API + PostgreSQL + Redis
│   ├── OVERVIEW.md
│   ├── DEPLOYMENT.md
│   ├── CONFIGURATION.md
│   ├── CAPACITY.md
│   └── OPERATIONS.md
│
├── media-node/                      ← MediaMTX + NVMe rolling buffer
│   ├── OVERVIEW.md
│   ├── DEPLOYMENT.md
│   ├── CONFIGURATION.md
│   ├── CAPACITY.md
│   ├── OPERATIONS.md
│   └── DVR-STRATEGY.md              ← DVR tiers, storage math, archival flow
│
├── processing/                      ← FFmpeg worker cluster
│   ├── OVERVIEW.md
│   ├── DEPLOYMENT.md
│   ├── CONFIGURATION.md
│   ├── CAPACITY.md
│   ├── OPERATIONS.md
│   └── MVP-GUIDE.md                 ← Step-by-step Vultr Mumbai deployment
│
└── storage/                         ← Cloudflare R2 + NVMe hot layer
    ├── OVERVIEW.md
    ├── DEPLOYMENT.md
    ├── CONFIGURATION.md
    ├── CAPACITY.md
    └── OPERATIONS.md
```

## Three-plane architecture summary

```
                         INTERNET
                             │
                    Cloudflare (WAF, CDN, R2)
                             │
               ┌─────────────────────────┐
               │      CONTROL PLANE      │
               │                         │
               │  SvelteKit (CF Pages)   │
               │         ↓               │
               │    Rust/Axum API        │
               │         ↓               │
               │  PostgreSQL │ Redis      │
               └──────┬──────────┬───────┘
                      │          │
               ┌──────▼───┐  ┌───▼──────────┐
               │  MEDIA   │  │  PROCESSING  │
               │  PLANE   │  │    PLANE     │
               │          │  │              │
               │ MediaMTX │  │   FFmpeg     │
               │  + NVMe  │  │  Workers     │
               └──────────┘  └──────────────┘
```

**Key rule:** Each plane scales independently. Adding a MediaMTX node,
FFmpeg worker, or Rust API instance is additive — existing live channels
and active processing jobs are not migrated.

## Quick links

| What you need | Go to |
|---|---|
| **First time here — MVP deployment** | [processing/MVP-GUIDE.md](processing/MVP-GUIDE.md) |
| Deploy a new API instance | [control-plane/DEPLOYMENT.md](control-plane/DEPLOYMENT.md) |
| Add a new media node | [media-node/DEPLOYMENT.md](media-node/DEPLOYMENT.md) |
| Add a new FFmpeg worker | [processing/DEPLOYMENT.md](processing/DEPLOYMENT.md) |
| Configure R2 storage | [storage/CONFIGURATION.md](storage/CONFIGURATION.md) |
| R2 and NVMe storage capacity planning | [storage/CAPACITY.md](storage/CAPACITY.md) |
| MediaMTX capacity planning | [media-node/CAPACITY.md](media-node/CAPACITY.md) |
| FFmpeg worker sizing | [processing/CAPACITY.md](processing/CAPACITY.md) |
| DVR tiers, storage math, archival | [media-node/DVR-STRATEGY.md](media-node/DVR-STRATEGY.md) |
| Drain a node for maintenance | [media-node/OPERATIONS.md](media-node/OPERATIONS.md) |
| Drain a worker for maintenance | [processing/OPERATIONS.md](processing/OPERATIONS.md) |
| Phase 2 Autoscaling Plan | [../architecture/PHASE2-AUTOSCALING-SPEC.md](../architecture/PHASE2-AUTOSCALING-SPEC.md) |
| Full architecture reference | [../architecture/PRODUCTION-ARCHITECTURE.md](../architecture/PRODUCTION-ARCHITECTURE.md) |

## Pilot infrastructure (Vultr Mumbai — ~$120–170/month before Postgres and R2)

The minimum viable production setup and **2-channel pilot** use **Vultr Mumbai** for compute.

| Server | Plan (Vultr) | Cost | Role |
|---|---|---|---|
| media-node-01 | vc2-4c-8gb (4 vCPU / 8 GB / 160 GB NVMe / 5 TB BW) | ~$48/mo | MediaMTX + 12h local NVMe DVR (hosts up to 2 streams) |
| worker-01 | vc2-4c-8gb (4 vCPU / 8 GB / 160 GB NVMe / 5 TB BW) | ~$48/mo | FFmpeg processing workers (all pools, warm anchor) |
| control-plane-01 | vc2-2c-4gb (2 vCPU / 4 GB / 80 GB NVMe) | ~$24/mo | Rust API, Redis, media orchestrator, realtime |
| **Cloud Storage** | Cloudflare R2 (12h to 48h warm DVR archival) | Usage (~$2–5/mo) | Zero-egress warm video storage |
| **Managed DB** | Supabase PostgreSQL | Free / Starter | Auth, metadata, RLS multitenancy |

> **DVR Sizing Note:** media-node-01 uses a **12-hour local NVMe rolling buffer** (~65 GB for 2 streams @ 6 Mbps), leaving ~95 GB free space (40% disk usage). Segments older than 12h are archived to Cloudflare R2 for up to **48h total DVR window**. An optional second media node can be added for physical HA redundancy or when stream count exceeds 2.

Provision with:
```bash
export PROVISION_HOST=<media-node-ip>
make provision-media-node     # from clippingtool-infra/

export PROVISION_HOST=<worker-ip>
make provision-worker
```

Or use Terraform:
```bash
cp terraform/environments/mvp-vultr/terraform.tfvars.example \
   terraform/environments/mvp-vultr/terraform.tfvars
# Fill in Vultr API key and SSH key fingerprint
make mvp-plan
make mvp-apply
```

See [processing/MVP-GUIDE.md](processing/MVP-GUIDE.md) for the complete step-by-step guide.
