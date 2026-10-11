# =============================================================================
# MVP environment — Vultr Mumbai
# =============================================================================
#
# This is the recommended starting configuration for 3–4 concurrent streams.
#
# Infrastructure:
#   Vultr Mumbai VPS → media node  (4 vCPU / 8 GB / 160 GB NVMe, ~$48/mo)
#   Vultr Mumbai VPS → FFmpeg worker (4 vCPU / 8 GB / 160 GB NVMe, ~$48/mo)
#   Supabase → PostgreSQL (managed, free/pro tier)
#   Upstash  → Redis (managed, TCP endpoint required for BLPOP)
#   Cloudflare R2 → object storage ($0 egress via CDN)
#
# Total compute cost: ~$96/month for 1 media node + 1 worker
# Scale: add workers independently as job queue depth grows
#
# Usage:
#   cd terraform/environments/mvp-vultr
#   cp terraform.tfvars.example terraform.tfvars
#   # edit terraform.tfvars with your API keys and SSH key IDs
#   terraform init
#   terraform plan
#   terraform apply
#
#   # After apply, run the provision scripts:
#   ./scripts/provision-media-node.sh <media-node-ip> ap-south-1
#   ./scripts/provision-worker.sh <worker-ip> ap-south-1 all
# =============================================================================

terraform {
  required_version = ">= 1.6"

  required_providers {
    vultr = {
      source  = "vultr/vultr"
      version = "~> 2.19"
    }
  }

  # Terraform state — store in Cloudflare R2 (S3-compatible, $0 egress)
  # Uncomment and fill in after creating the state bucket:
  # backend "s3" {
  #   bucket                      = "clippingtool-terraform-state"
  #   key                         = "mvp-vultr/terraform.tfstate"
  #   region                      = "auto"
  #   endpoint                    = "https://<account-id>.r2.cloudflarestorage.com"
  #   access_key                  = var.r2_access_key
  #   secret_key                  = var.r2_secret_key
  #   skip_credentials_validation = true
  #   skip_metadata_api_check     = true
  #   skip_region_validation      = true
  #   force_path_style            = true
  # }
}

provider "vultr" {
  api_key = var.vultr_api_key
}

# ─── Media node (MediaMTX + DVR) ──────────────────────────────────────────────
module "media_node" {
  source       = "../../providers/vultr/media-node"
  vultr_api_key = var.vultr_api_key
  region       = var.region
  server_count = var.media_node_count    # MVP: 1
  plan         = "vc2-4c-8gb"           # 4 vCPU / 8 GB / 160 GB NVMe (~$48/mo)
  ssh_key_id   = var.ssh_key_id
}

# ─── FFmpeg worker ────────────────────────────────────────────────────────────
module "worker" {
  source       = "../../providers/vultr/worker"
  vultr_api_key = var.vultr_api_key
  region       = var.region
  server_count = var.worker_count        # MVP: 1
  plan         = "vc2-4c-8gb"           # 4 vCPU / 8 GB / 180 GB NVMe (~$48/mo)
  ssh_key_id   = var.ssh_key_id
}

# ─── Variables ────────────────────────────────────────────────────────────────

variable "vultr_api_key" {
  description = "Vultr API key (https://my.vultr.com/settings/#settingsapi)"
  type        = string
  sensitive   = true
}

variable "ssh_key_id" {
  description = "Vultr SSH key ID (from account → SSH Keys)"
  type        = string
}

variable "region" {
  description = "Vultr region ID. bom = Mumbai (recommended for India traffic)"
  type        = string
  default     = "bom"
}

variable "media_node_count" {
  description = "Number of MediaMTX nodes. Start with 1."
  type        = number
  default     = 1
}

variable "worker_count" {
  description = "Number of FFmpeg workers. Start with 1. Add more as queue depth grows."
  type        = number
  default     = 1
}

# ─── Outputs ──────────────────────────────────────────────────────────────────

output "media_node_ips" {
  description = "IPs of media nodes — configure RTMP ingest to these"
  value       = module.media_node.server_ips
}

output "worker_ips" {
  description = "IPs of FFmpeg workers — stateless, no public ports needed"
  value       = module.worker.server_ips
}

output "next_steps" {
  value = <<-MSG

    ─────────────────────────────────────────────────────
    Terraform apply complete.

    Run the provision scripts to configure each server:

    # Media node (MediaMTX + DVR recording agent):
    ./scripts/provision-media-node.sh ${try(module.media_node.server_ips[0], "<media-node-ip>")} ap-south-1

    # FFmpeg worker (stateless job consumer):
    ./scripts/provision-worker.sh ${try(module.worker.server_ips[0], "<worker-ip>")} ap-south-1 all

    Each script will tell you which secrets to fill in
    before starting the services.
    ─────────────────────────────────────────────────────
  MSG
}
