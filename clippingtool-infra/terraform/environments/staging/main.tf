# Staging environment — Hetzner compute, Hetzner managed database and Redis
#
# Smaller server classes than production. Use for testing deployments
# before promoting to production.

terraform {
  required_version = ">= 1.6"

  backend "s3" {
    # TODO: Configure Terraform state backend
    # Options: Terraform Cloud, AWS S3, Hetzner Object Storage
    # bucket = "clippingtool-terraform-state"
    # key    = "staging/terraform.tfstate"
    # region = "eu-central-1"
  }
}

# ─── Media nodes ──────────────────────────────────────────────────────────────
module "media_nodes" {
  source       = "../../providers/hetzner/media-node"
  region       = "eu-west"
  server_count = 1  # 1 node sufficient for staging
  ssh_key_name = var.hetzner_ssh_key_name

  providers = {
    hcloud = hcloud
  }
}

# ─── FFmpeg workers ──────────────────────────────────────────────────────────
module "workers" {
  source       = "../../providers/hetzner/worker"
  region       = "eu-west"
  server_count = 1
  ssh_key_name = var.hetzner_ssh_key_name

  providers = {
    hcloud = hcloud
  }
}

# ─── API servers ──────────────────────────────────────────────────────────────
module "api_servers" {
  source       = "../../providers/hetzner/api-server"
  region       = "eu-west"
  server_count = 1  # 1 is fine for staging
  ssh_key_name = var.hetzner_ssh_key_name

  providers = {
    hcloud = hcloud
  }
}

# ─── Variables ────────────────────────────────────────────────────────────────
variable "hetzner_ssh_key_name" {
  description = "SSH key name registered in Hetzner Cloud console"
  type        = string
}

variable "hcloud_token" {
  type      = string
  sensitive = true
}

# ─── Provider ─────────────────────────────────────────────────────────────────
provider "hcloud" {
  token = var.hcloud_token
}

# ─── Outputs ──────────────────────────────────────────────────────────────────
output "media_node_ips" {
  value = module.media_nodes.server_ips
}

output "worker_ips" {
  value = module.workers.server_ips
}

output "api_server_ips" {
  value = module.api_servers.server_ips
}
