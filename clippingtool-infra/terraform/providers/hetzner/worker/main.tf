terraform {
  required_providers {
    hcloud = {
      source  = "hetznercloud/hcloud"
      version = "~> 1.45"
    }
  }
}

# Hetzner FFmpeg worker servers — high core count for parallel transcoding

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

locals {
  location_map = {
    "eu-west"    = "nbg1"
    "eu-central" = "fsn1"
    "us-east"    = "ash"
  }
  location = lookup(local.location_map, var.region, "nbg1")
}

resource "hcloud_server" "worker" {
  count       = var.server_count
  name        = "clippingtool-worker-${var.region}-${count.index + 1}"
  server_type = "cx41"  # TODO: use CCX series (dedicated vCPU) for production transcode workload
  image       = "debian-12"
  location    = local.location
  ssh_keys    = [var.ssh_key_name]

  # Attach to private network — Redis queue is only reachable on this network
  network {
    network_id = var.network_id
  }

  labels = {
    role       = "worker"
    region     = var.region
    managed_by = "terraform"
  }

  depends_on = [var.subnet_id]
}

output "server_ips" {
  value = hcloud_server.worker[*].ipv4_address
}

output "server_private_ips" {
  value = [for s in hcloud_server.worker : s.network[*].ip]
}
