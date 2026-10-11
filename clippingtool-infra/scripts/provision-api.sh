#!/usr/bin/env bash
# Provision a new Rust API server.
#
# Usage: ./scripts/provision-api.sh <server-ip>

set -euo pipefail

SERVER_IP="${1:?Usage: $0 <server-ip>}"
REPO_URL="${REPO_URL:-https://github.com/yourorg/clippingtool-api}"
TYPES_REPO_URL="${TYPES_REPO_URL:-https://github.com/yourorg/clippingtool-types}"

echo "==> Provisioning API server: ${SERVER_IP}"

ssh -o StrictHostKeyChecking=no "root@${SERVER_IP}" bash << REMOTE_SCRIPT
set -euo pipefail

apt-get update -q
apt-get upgrade -y -q
apt-get install -y --no-install-recommends \
    curl git ca-certificates ufw docker.io docker-compose-v2 unattended-upgrades

sed -i 's/^PermitRootLogin yes/PermitRootLogin prohibit-password/' /etc/ssh/sshd_config
systemctl reload sshd

echo "--- Firewall"
ufw --force reset
ufw default deny incoming
ufw default allow outgoing
ufw allow 22/tcp
ufw allow 8080/tcp  # API (Cloudflare will proxy this; restrict to CF IPs in production)
ufw --force enable

echo "--- Create system user"
useradd --system --create-home --shell /bin/bash clippingtool 2>/dev/null || true
usermod -aG docker clippingtool

echo "--- Clone repos"
mkdir -p /opt/clippingtool
git clone ${TYPES_REPO_URL} /opt/clippingtool/types
git clone ${REPO_URL} /opt/clippingtool/api
chown -R clippingtool:clippingtool /opt/clippingtool

echo "--- Create .env from template"
cp /opt/clippingtool/api/.env.example /opt/clippingtool/api/.env

echo "==> API provisioning complete on ${SERVER_IP}"
echo "Next steps:"
echo "  1. Edit /opt/clippingtool/api/.env with all required values"
echo "  2. cd /opt/clippingtool && docker build -f api/Dockerfile -t clippingtool-api ."
echo "  3. docker run -d --name api --env-file api/.env -p 8080:8080 clippingtool-api"
echo "  4. Full guide: https://github.com/yourorg/clippingtool-docs/blob/main/runbooks/RUNBOOK-deploy-api.md"
REMOTE_SCRIPT

echo "==> API provisioning complete for ${SERVER_IP}"
