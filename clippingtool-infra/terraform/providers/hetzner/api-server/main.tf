terraform {
  required_providers {
    hcloud = {
      source  = "hetznercloud/hcloud"
      version = "~> 1.45"
    }
  }
}

# Hetzner API server — stateless VPS, run 2+ for redundancy

variable "hcloud_token" {
  type      = string
  sensitive = true
  default   = ""  # inherited from provider config in root module
}

variable "region" {
  type = string
}

variable "server_count" {
  type    = number
  default = 2  # Always run at least 2 for HA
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

locals {
  location_map = {
    "eu-west"    = "nbg1"
    "eu-central" = "fsn1"
    "us-east"    = "ash"
  }
  location = lookup(local.location_map, var.region, "nbg1")
}

resource "hcloud_server" "api" {
  count       = var.server_count
  name        = "clippingtool-api-${var.region}-${count.index + 1}"
  server_type = "cx21"  # 2 vCPU, 4 GB RAM — suitable for stateless API
  image       = "debian-12"
  location    = local.location
  ssh_keys    = [var.ssh_key_name]

  # Attach to private network on boot so all inter-service traffic stays internal
  network {
    network_id = var.network_id
  }

  labels = {
    role       = "api"
    region     = var.region
    managed_by = "terraform"
  }

  depends_on = [var.subnet_id]
}

output "server_ips" {
  value = hcloud_server.api[*].ipv4_address
}

output "server_private_ips" {
  value = [for s in hcloud_server.api : s.network[*].ip]
}
