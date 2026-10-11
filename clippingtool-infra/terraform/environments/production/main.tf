# Production environment — 100% Hetzner
#
# All compute AND managed services on Hetzner to eliminate cross-provider
# egress costs. Hetzner dedicated servers include 20 TB/month outbound
# traffic, which covers MediaMTX RTMP push and HLS delivery.
#
# Architecture:
#   Hetzner AX series (dedicated) → MediaMTX nodes (NVMe, high throughput)
#   Hetzner AX/CCX series         → FFmpeg workers (high CPU core count)
#   Hetzner CX series (VPS ×2+)   → Rust API (stateless, cheap)
#   Hetzner Managed PostgreSQL     → Database (same network, zero egress)
#   Hetzner Managed Redis          → Queue/cache (same network, zero egress)
#   Cloudflare R2                  → Object storage ($0 egress to CDN)
#
# Why not AWS RDS/ElastiCache?
#   Hetzner compute → AWS managed services = cross-provider egress on
#   every DB query and Redis operation from the API servers.
#   Hetzner Managed DB runs PostgreSQL 15 with PITR — same engine,
#   stays inside the Hetzner private network.
#   See ADR discussion in clippingtool-docs for full cost analysis.
#
# AWS modules are kept in providers/aws/ if you later need them.

# Remote state: Cloudflare R2 (S3-compatible, $0 egress between Hetzner and CF).
#
# Bootstrap once per environment:
#   1. Create an R2 bucket named "clippingtool-terraform-state" in the CF dashboard.
#   2. Create an R2 API token with Object Read & Write on that bucket.
#   3. Export credentials before running terraform init:
#        export AWS_ACCESS_KEY_ID=<r2-access-key-id>
#        export AWS_SECRET_ACCESS_KEY=<r2-secret-access-key>
#   4. Run: terraform init -backend-config=backend.hcl
#      where backend.hcl contains the endpoint line with your account ID.
#      Example backend.hcl (do NOT commit this file):
#        endpoint = "https://YOUR_ACCOUNT_ID.r2.cloudflarestorage.com"
#
# See: clippingtool-infra/RUNBOOK.md § "Terraform state bootstrap"

terraform {
  required_version = ">= 1.6"

  required_providers {
    hcloud = {
      source  = "hetznercloud/hcloud"
      version = "~> 1.45"
    }
  }

  backend "s3" {
    bucket                      = "clippingtool-terraform-state"
    key                         = "production/terraform.tfstate"
    region                      = "auto"
    # endpoint is injected via -backend-config=backend.hcl (contains account ID)
    # access_key / secret_key are read from AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY env vars
    skip_credentials_validation = true
    skip_metadata_api_check     = true
    skip_region_validation      = true
    force_path_style            = true
  }
}

provider "hcloud" {
  token = var.hcloud_token
}

# ─── Private network ──────────────────────────────────────────────────────────
# All servers communicate over this private network — DB and Redis are never
# reachable from the public internet. Hetzner private networking has zero
# additional egress cost within the same datacenter.
resource "hcloud_network" "main" {
  name     = "clippingtool-${var.env_name}"
  ip_range = "10.0.0.0/8"
}

resource "hcloud_network_subnet" "main" {
  type         = "cloud"
  network_id   = hcloud_network.main.id
  network_zone = var.network_zone
  ip_range     = "10.0.1.0/24"
}

# ─── Media nodes (MediaMTX + NVMe) ────────────────────────────────────────────
module "media_nodes" {
  source          = "../../providers/hetzner/media-node"
  region          = var.hetzner_region
  server_count    = var.media_node_count
  ssh_key_name    = var.hetzner_ssh_key_name
  network_id      = hcloud_network.main.id
  subnet_id       = hcloud_network_subnet.main.id
}

# ─── FFmpeg workers ───────────────────────────────────────────────────────────
module "workers" {
  source       = "../../providers/hetzner/worker"
  region       = var.hetzner_region
  server_count = var.worker_count
  ssh_key_name = var.hetzner_ssh_key_name
  network_id   = hcloud_network.main.id
  subnet_id    = hcloud_network_subnet.main.id
}

# ─── Rust API servers ─────────────────────────────────────────────────────────
module "api_servers" {
  source       = "../../providers/hetzner/api-server"
  region       = var.hetzner_region
  server_count = var.api_server_count
  ssh_key_name = var.hetzner_ssh_key_name
  network_id   = hcloud_network.main.id
  subnet_id    = hcloud_network_subnet.main.id
}

# ─── Load balancer (API tier) ─────────────────────────────────────────────────
# Terminates HTTPS from Cloudflare (origin pull cert) and round-robins to
# API server instances. Health check: GET /health on port 8080.
resource "hcloud_load_balancer" "api" {
  name               = "clippingtool-api-lb-${var.env_name}"
  load_balancer_type = "lb11"   # 5 Gbps, 25 services, 10k concurrent conns
  location           = var.hetzner_region
  labels = {
    role       = "api-lb"
    managed_by = "terraform"
  }
}

resource "hcloud_load_balancer_network" "api" {
  load_balancer_id = hcloud_load_balancer.api.id
  network_id       = hcloud_network.main.id
}

resource "hcloud_load_balancer_service" "api_http" {
  load_balancer_id = hcloud_load_balancer.api.id
  protocol         = "tcp"
  listen_port      = 443
  destination_port = 8080

  health_check {
    protocol = "http"
    port     = 8080
    interval = 10
    timeout  = 5
    retries  = 3
    http {
      path         = "/health"
      status_codes = ["200"]
    }
  }
}

resource "hcloud_load_balancer_target" "api_servers" {
  type             = "label_selector"
  load_balancer_id = hcloud_load_balancer.api.id
  label_selector   = "role=api"
  use_private_ip   = true
}

# ─── Secondary AZ: API servers (DR region) ────────────────────────────────────
# A small standby fleet in Falkenstein (fsn1) provides cross-datacenter
# redundancy. The primary load balancer routes to both regions.
# In steady state, both regions handle traffic. On primary-region failure,
# Cloudflare health checks detect the LB going down and the secondary
# region continues serving requests (via Cloudflare failover DNS / Argo).
#
# Secondary is intentionally smaller — scale up via var.dr_api_server_count
# when promoting the secondary to primary during an incident.
resource "hcloud_network_subnet" "dr" {
  count        = var.dr_api_server_count > 0 ? 1 : 0
  type         = "cloud"
  network_id   = hcloud_network.main.id
  network_zone = var.dr_network_zone
  ip_range     = "10.0.2.0/24"
}

module "api_servers_dr" {
  count        = var.dr_api_server_count > 0 ? 1 : 0
  source       = "../../providers/hetzner/api-server"
  region       = var.dr_region
  server_count = var.dr_api_server_count
  ssh_key_name = var.hetzner_ssh_key_name
  network_id   = hcloud_network.main.id
  subnet_id    = hcloud_network_subnet.dr[0].id
}

# ─── Hetzner Managed PostgreSQL ───────────────────────────────────────────────
# Same Hetzner datacenter as primary API servers — zero cross-provider egress.
# Supports PostgreSQL 15, PITR, automated daily backups, read replicas.
# Read replicas can be promoted to primary in a DR scenario via Hetzner dashboard.
resource "hcloud_managed_database_postgresql" "main" {
  name       = "clippingtool-${var.env_name}"
  type       = var.db_server_type   # e.g. "cx21" for 2 vCPU, 4 GB RAM
  version    = "15"
  location   = var.hetzner_region

  # Maintenance window — off-peak for your users
  maintenance {
    day_of_week = "sunday"
    hour        = "03"
  }
}

# ─── Hetzner Managed Redis ────────────────────────────────────────────────────
# Same Hetzner datacenter — zero cross-provider egress on queue operations.
resource "hcloud_managed_database_redis" "main" {
  name     = "clippingtool-redis-${var.env_name}"
  type     = var.redis_server_type  # e.g. "cx11" for 1 vCPU, 2 GB RAM
  version  = "7"
  location = var.hetzner_region
}

# ─── Variables ────────────────────────────────────────────────────────────────
variable "hcloud_token" {
  description = "Hetzner Cloud API token"
  type        = string
  sensitive   = true
}

variable "hetzner_ssh_key_name" {
  description = "Name of the SSH key registered in Hetzner Cloud"
  type        = string
}

variable "hetzner_region" {
  description = "Hetzner datacenter region: nbg1 | fsn1 | hel1 | ash | hil"
  type        = string
  default     = "nbg1"  # Nuremberg — low-latency to EU; change to ash for US-East
}

variable "env_name" {
  description = "Environment name suffix for resource naming"
  type        = string
  default     = "prod"
}

variable "media_node_count" {
  description = "Number of MediaMTX dedicated nodes to provision"
  type        = number
  default     = 2
}

variable "worker_count" {
  description = "Number of FFmpeg worker servers to provision"
  type        = number
  default     = 2
}

variable "api_server_count" {
  description = "Number of Rust API VPS instances to provision"
  type        = number
  default     = 2
}

variable "db_server_type" {
  description = "Hetzner Managed DB server type"
  type        = string
  default     = "cx21"
}

variable "redis_server_type" {
  description = "Hetzner Managed Redis server type"
  type        = string
  default     = "cx11"
}

variable "network_zone" {
  description = "Hetzner network zone for the primary subnet: eu-central | us-east | ap-southeast"
  type        = string
  default     = "eu-central"
}

variable "dr_region" {
  description = "Disaster-recovery region for secondary API server fleet. Set to 'eu-central' for Falkenstein."
  type        = string
  default     = "eu-central"
}

variable "dr_network_zone" {
  description = "Hetzner network zone for the DR subnet. Should match dr_region."
  type        = string
  default     = "eu-central"
}

variable "dr_api_server_count" {
  description = "Number of API servers in the DR region. Set to 0 to disable DR fleet."
  type        = number
  default     = 1
}

# ─── Outputs ──────────────────────────────────────────────────────────────────
output "media_node_ips"         { value = module.media_nodes.server_ips }
output "worker_ips"             { value = module.workers.server_ips }
output "api_server_ips"         { value = module.api_servers.server_ips }
output "api_server_dr_ips"      { value = var.dr_api_server_count > 0 ? module.api_servers_dr[0].server_ips : [] }
output "load_balancer_ip"       { value = hcloud_load_balancer.api.ipv4 }
output "private_network_id"     { value = hcloud_network.main.id }
output "db_host"                { value = hcloud_managed_database_postgresql.main.host }
output "db_port"                { value = hcloud_managed_database_postgresql.main.port }
output "redis_host"             { value = hcloud_managed_database_redis.main.host }
output "redis_port"             { value = hcloud_managed_database_redis.main.port }
