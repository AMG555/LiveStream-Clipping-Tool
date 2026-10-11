terraform {
  required_providers {
    vultr = {
      source  = "vultr/vultr"
      version = "~> 2.19"
    }
    null = {
      source  = "hashicorp/null"
      version = "~> 3.2"
    }
  }
}

# =============================================================================
# Vultr Media Node — MVP spec
# =============================================================================
#
# MVP: 4 vCPU / 8 GB / 160 GB NVMe / Mumbai / ~$48/month (vc2-4c-8gb)
#
# Tiered DVR storage math at ~6 Mbps per stream:
#   2 streams × 12h local NVMe = ~65 GB (leaves ~95 GB free space, 40% disk usage)
#   Segments older than 12h archived to Cloudflare R2 for up to 48h total DVR window.
#
# Vultr Plan IDs (High Performance AMD):
#   vc2-4c-8gb   = 4 vCPU / 8 GB / 160 GB   (~$48/month) ← MVP media node
#   vc2-8c-16gb  = 8 vCPU / 16 GB / 350 GB  (~$96/month) ← scale-up (4+ streams)
#   vc2-16c-32gb = 16 vCPU / 32 GB / 640 GB (~$192/month)
#
# Vultr Region IDs:
#   bom  = Mumbai, India    ← recommended
#   sgp  = Singapore
#   lhr  = London, UK
#   ewr  = New Jersey, US
#   ams  = Amsterdam, NL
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
  description = "Number of media node instances (start with 1)"
  type        = number
  default     = 1
}

variable "plan" {
  description = "Vultr plan ID"
  type        = string
  default     = "vc2-4c-8gb"  # 4 vCPU / 8 GB / 160 GB — MVP media node ($48/mo)
}

variable "ssh_key_id" {
  description = "Vultr SSH key ID (from your Vultr account)"
  type        = string
}

provider "vultr" {
  api_key = var.vultr_api_key
}

resource "vultr_instance" "media_node" {
  count       = var.server_count
  label       = "clippingtool-media-${var.region}-${count.index + 1}"
  plan        = var.plan
  region      = var.region
  os_id       = 2136  # Ubuntu 24.04 LTS x64
  ssh_key_ids = [var.ssh_key_id]

  tags = ["clippingtool", "media-node", var.region]

  # User data: minimal bootstrap
  # Full provisioning is done by provision-media-node.sh after the instance is ready.
  # NVMe setup (format + mount + recording dir) runs as part of provisioning.
  user_data = <<-EOF
    #!/bin/bash
    apt-get update -q
    apt-get install -y --no-install-recommends curl ca-certificates ufw
    ufw --force reset
    ufw default deny incoming
    ufw default allow outgoing
    ufw allow 22/tcp    # SSH
    ufw allow 1935/tcp  # RTMP ingest
    ufw allow 8888/tcp  # HLS playback
    ufw allow 8890/udp  # SRT ingest (MediaMTX default SRT port)
    ufw allow 8085/tcp  # VPC segment read server (workers)
    # Port 9997 (MediaMTX API) is NOT opened — agent uses localhost only
    ufw --force enable
  EOF
}

# =============================================================================
# Ingest and VPC firewall remediation — runs on every `terraform apply`
# =============================================================================
#
# `user_data` only executes on first boot. This `null_resource` ensures that
# existing instances also get the SRT and VPC read rules applied, and that any future
# `terraform apply` re-verifies the rules are in place.
#
# `triggers` includes the instance ID so the provisioner re-runs whenever
# the instance is replaced. Adding `always_run = timestamp()` would re-apply
# on every plan — omitted here to avoid unnecessary SSH connections in CI.
#
# SSH access: uses the same key pair registered in Vultr (ssh_key_ids).
# The private key path is read from SSH_PRIVATE_KEY_PATH (default: ~/.ssh/id_rsa).
# Override: SSH_PRIVATE_KEY_PATH=/path/to/key terraform apply

variable "ssh_private_key_path" {
  description = "Path to the SSH private key for remote-exec provisioner"
  type        = string
  default     = "~/.ssh/id_rsa"
}

resource "null_resource" "srt_firewall" {
  count = var.server_count

  # Re-run whenever the instance changes (e.g. replacement after plan update)
  triggers = {
    instance_id = vultr_instance.media_node[count.index].id
  }

  connection {
    type        = "ssh"
    user        = "root"
    private_key = file(var.ssh_private_key_path)
    host        = vultr_instance.media_node[count.index].main_ip
    timeout     = "5m"
  }

  provisioner "remote-exec" {
    inline = [
      # Idempotent: ufw skips duplicate rules silently
      "ufw allow 8890/udp comment 'SRT ingest (MediaMTX)'",
      "ufw allow 8085/tcp comment 'VPC segment read server (workers)'",
      "ufw reload",
      # Fail loudly if the rule is not present after reload
      "ufw status | grep -q '8890/udp' || { echo 'ERROR: SRT rule missing after reload'; exit 1; }",
      "ufw status | grep -q '8085/tcp' || { echo 'ERROR: VPC read rule missing after reload'; exit 1; }",
    ]
  }

  depends_on = [vultr_instance.media_node]
}

output "server_ips" {
  description = "Public IPs of media node instances"
  value       = vultr_instance.media_node[*].main_ip
}

output "server_ids" {
  description = "Vultr instance IDs"
  value       = vultr_instance.media_node[*].id
}
