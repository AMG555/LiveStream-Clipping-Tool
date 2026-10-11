# API server module interface.
# Provider-specific implementations are in providers/hetzner/api-server/.
# This file documents the expected interface; it does not provision resources directly.
#
# API servers require:
# - 2–4 vCPU VPS (stateless Rust process; vertically scalable)
# - 4–16 GB RAM
# - Standard SSD (no NVMe needed; API is compute + network, not storage)
# - Private network access to the same Hetzner datacenter as DB and Redis
#
# See providers/hetzner/api-server/main.tf for the Hetzner implementation.
