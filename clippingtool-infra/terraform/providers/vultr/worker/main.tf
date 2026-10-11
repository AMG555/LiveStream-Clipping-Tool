terraform {
  required_providers {
    vultr = {
      source  = "vultr/vultr"
      version = "~> 2.19"
    }
  }
}

# =============================================================================
# Vultr FFmpeg Worker — MVP spec
# =============================================================================
#
# MVP: 4 vCPU / 8 GB / 180 GB NVMe / Mumbai / ~$48/month
#
# This is the recommended starting point for 3–4 concurrent streams.
# The worker is stateless — all outputs go to R2, temp files are deleted
# after each job. Add more workers by incrementing server_count.
#
# Plan IDs (Vultr High Performance AMD):
#   vc2-4c-8gb     = 4 vCPU / 8 GB / 180 GB NVMe  (~$48/month)   ← MVP
#   vc2-8c-16gb    = 8 vCPU / 16 GB / 320 GB NVMe (~$96/month)   ← upgrade
#   vc2-16c-32gb   = 16 vCPU / 32 GB / 640 GB NVMe (~$192/month) ← scale
#
# Region IDs:
#   bom  = Mumbai, India       ← recommended for IN traffic
#   sgp  = Singapore
#   lhr  = London, UK
#   ewr  = New Jersey, US
# =============================================================================

variable "vultr_api_key" {
  description = "Vultr API key"
  type        = string
  sensitive   = true
}

variable "region" {
  description = "Vultr region ID (e.g. bom = Mumbai)"
  type        = string
  default     = "bom"
}

variable "server_count" {
  description = "Number of worker instances"
  type        = number
  default     = 1
}

variable "plan" {
  description = "Vultr plan ID"
  type        = string
  default     = "vc2-4c-8gb"  # 4 vCPU / 8 GB / 180 GB — MVP
}

variable "ssh_key_id" {
  description = "Vultr SSH key ID (from your Vultr account)"
  type        = string
}

provider "vultr" {
  api_key = var.vultr_api_key
}

resource "vultr_instance" "worker" {
  count       = var.server_count
  label       = "clippingtool-worker-${var.region}-${count.index + 1}"
  plan        = var.plan
  region      = var.region
  os_id       = 2136  # Ubuntu 24.04 LTS x64
  ssh_key_ids = [var.ssh_key_id]

  tags = ["clippingtool", "worker", var.region]

  # User data: minimal bootstrap
  # Full provisioning is done by provision-worker.sh after the instance is ready.
  user_data = <<-EOF
    #!/bin/bash
    apt-get update -q
    apt-get install -y --no-install-recommends curl ca-certificates ufw
    ufw --force reset
    ufw default deny incoming
    ufw default allow outgoing
    ufw allow 22/tcp
    ufw --force enable
  EOF
}

output "server_ips" {
  description = "Public IPs of provisioned worker instances"
  value       = vultr_instance.worker[*].main_ip
}

output "server_ids" {
  description = "Vultr instance IDs"
  value       = vultr_instance.worker[*].id
}
