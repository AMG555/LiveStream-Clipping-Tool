terraform {
  required_providers {
    hcloud = {
      source  = "hetznercloud/hcloud"
      version = "~> 1.45"
    }
  }
}

# ─── Hetzner media-node implementation ────────────────────────────────────────
#
# Uses Hetzner AX series dedicated servers (bare-metal) for maximum NVMe and CPU
# performance at predictable monthly cost.
#
# Reference hardware for ~20 channels @ 1080p:
#   AX41: 8c/16t AMD, 64GB RAM, 2x 512GB NVMe — good starting point
#   AX51: 16c/32t AMD, 64GB RAM, 2x 512GB NVMe — higher capacity
#
# TODO: Replace placeholder values with real Hetzner resource types
# after benchmarking. See: docs/CAPACITY-PLANNING.md

variable "hcloud_token" {
  description = "Hetzner Cloud API token"
  type        = string
  sensitive   = true
  default     = ""  # inherited from provider config in root module
}

variable "region" {
  type = string
}

variable "server_count" {
  type    = number
  default = 1
}

variable "ssh_key_name" {
  type = string
}

variable "network_id" {
  description = "Hetzner private network ID — servers attach to this network"
  type        = string
}

variable "subnet_id" {
  description = "Hetzner network subnet ID"
  type        = string
}

# Hetzner location mapping
locals {
  location_map = {
    "eu-west"    = "nbg1"   # Nuremberg
    "eu-central" = "fsn1"   # Falkenstein
    "us-east"    = "ash"    # Ashburn
  }
  location = lookup(local.location_map, var.region, "nbg1")
}

resource "hcloud_server" "media_node" {
  count       = var.server_count
  name        = "clippingtool-media-${var.region}-${count.index + 1}"
  server_type = "ax41"  # TODO: benchmark and adjust
  image       = "debian-12"
  location    = local.location
  ssh_keys    = [var.ssh_key_name]

  # Attach to private network on boot so control-plane traffic stays internal
  network {
    network_id = var.network_id
  }

  labels = {
    role        = "media-node"
    region      = var.region
    managed_by  = "terraform"
  }

  depends_on = [var.subnet_id]
}

output "server_ips" {
  value = hcloud_server.media_node[*].ipv4_address
}

output "server_ids" {
  value = hcloud_server.media_node[*].id
}

output "server_private_ips" {
  value = [for s in hcloud_server.media_node : s.network[*].ip]
}
