#!/usr/bin/env bash
# Configure ufw firewall rules for each server type.
# Run on each server after provisioning.
#
# Usage: ./scripts/firewall-setup.sh <type>
# Types: media-node | worker | api

set -euo pipefail

SERVER_TYPE="${1:?Usage: $0 <media-node|worker|api>}"

echo "==> Configuring firewall for server type: ${SERVER_TYPE}"

ufw --force reset
ufw default deny incoming
ufw default allow outgoing
ufw allow 22/tcp  # Always allow SSH

case "$SERVER_TYPE" in
  media-node)
    ufw allow 1935/tcp  # RTMP ingest (public)
    ufw allow 8888/tcp  # HLS playback (public)
    # Port 9997 (MediaMTX API) is bound to 127.0.0.1 — NOT opened in firewall
    # Port 9998 (Prometheus metrics) is bound to 127.0.0.1 — NOT opened in firewall
    echo "==> Media node firewall: SSH, RTMP (1935), HLS (8888)"
    ;;

  worker)
    # Workers are outbound-only. No inbound ports beyond SSH.
    echo "==> Worker firewall: SSH only (workers have no inbound service ports)"
    ;;

  api)
    ufw allow 8080/tcp  # API HTTP (restrict to Cloudflare IPs in production)
    # TODO: restrict port 8080 to Cloudflare IP ranges only:
    # https://www.cloudflare.com/ips/
    echo "==> API firewall: SSH, API HTTP (8080)"
    ;;

  *)
    echo "ERROR: Unknown server type: ${SERVER_TYPE}"
    echo "Valid types: media-node, worker, api"
    exit 1
    ;;
esac

ufw --force enable
ufw status verbose
echo "==> Firewall configured"
