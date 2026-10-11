# Terraform — ClippingTool Infrastructure

## Provider strategy

| Resource | MVP Provider | Scale-up Option |
|---|---|---|
| MediaMTX nodes | **Vultr Mumbai** (vc2-4c-8gb) | Hetzner AX series bare-metal |
| FFmpeg workers | **Vultr Mumbai** (vc2-4c-8gb) | Hetzner CCX series dedicated vCPU |
| API servers | **Vultr** (vc2-2c-4gb) | Hetzner CX series VPS |
| PostgreSQL | **Supabase** (managed, port 5432) | AWS RDS (multi-AZ) |
| Redis | **Upstash** (managed, TCP `rediss://`) | AWS ElastiCache |

> **CRITICAL:** PostgreSQL must always use port **5432** (session mode).
> Never use Supabase's port 6543 (transaction pooler — silently breaks RLS).
> Redis must use TCP `rediss://` — BLPOP does not work with Upstash HTTP REST.

## Module structure

```
modules/               — Provider-agnostic interfaces (variables + outputs)
  worker/
  media-node/
  api-server/
  database/
  redis/

providers/
  vultr/               — Vultr Cloud Compute (MVP target)
    worker/            — vc2-4c-8gb Mumbai worker
    media-node/        — vc2-4c-8gb Mumbai media node
  hetzner/             — Hetzner Cloud / dedicated (scale-up)
    worker/
    media-node/
    api-server/
  aws/                 — AWS managed services
    database/          — RDS PostgreSQL
    redis/             — ElastiCache

environments/
  mvp-vultr/           — START HERE: 1 media node + 1 worker (Vultr Mumbai ~$96/mo)
  staging/             — Minimal staging environment
  production/          — Production (Hetzner compute + AWS managed services)
```

## Getting started (MVP — Vultr Mumbai)

### Prerequisites

```bash
# Install Terraform
brew install terraform  # macOS
# or: https://developer.hashicorp.com/terraform/downloads
```

### Configure credentials

```bash
# Vultr
export TF_VAR_vultr_api_key="your-vultr-api-key"

# SSH key fingerprint (create in Vultr dashboard → Account → SSH Keys)
export TF_VAR_ssh_key_fingerprint="your-ssh-key-fingerprint"
```

### MVP plan and apply

```bash
cd terraform/environments/mvp-vultr

# Copy and fill the variables file
cp terraform.tfvars.example terraform.tfvars
# Edit terraform.tfvars with your Vultr API key and SSH key fingerprint

terraform init
terraform plan
terraform apply
```

Or via Makefile from `clippingtool-infra/`:

```bash
make mvp-plan     # preview
make mvp-apply    # create infrastructure
```

### After provisioning

```bash
# Get the IP addresses from terraform output
terraform output

# Provision each server (installs Docker, configures service)
export PROVISION_HOST=$(terraform output -raw media_node_ip)
make provision-media-node

export PROVISION_HOST=$(terraform output -raw worker_ip)
make provision-worker

# Benchmark before setting capacity targets
export PROVISION_HOST=$(terraform output -raw media_node_ip)
make bench-media-node

export PROVISION_HOST=$(terraform output -raw worker_ip)
make bench-worker
```

## State management

**Never store Terraform state locally in production.**

Configure a remote backend in each environment's `main.tf`:
- **Terraform Cloud** — simplest, free for small teams (recommended)
- **AWS S3 + DynamoDB lock** — standard enterprise choice
- **Cloudflare R2** — if staying fully on Cloudflare-adjacent stack

## Provider comparison

| Use Vultr for | Use Hetzner for | Use AWS for |
|---|---|---|
| MVP — predictable compute pricing | High-capacity dedicated NVMe (AX102) | Managed PostgreSQL (RDS with PITR, multi-AZ) |
| Mumbai (India) region | EU/US data centres | Managed Redis (ElastiCache) |
| Simple billing, good API | Bare-metal for 10+ channels/node | Auto-scaling storage |
| Fast provisioning | Sub-$100/month dedicated | Enterprise managed services |

## Benchmark before committing

Always benchmark actual MediaMTX and FFmpeg workloads before choosing server classes.

```bash
make bench-worker         # scripts/benchmark-worker.sh
make bench-media-node     # scripts/benchmark-media-node.sh
```

Set `CAPACITY_STREAMS` and `MAX_CONCURRENCY` based on **measured** results, not
estimated ones. See the capacity planning docs:
- `clippingtool-docs/servers/media-node/CAPACITY.md`
- `clippingtool-docs/servers/processing/CAPACITY.md`
