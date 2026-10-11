#!/usr/bin/env bash
# =============================================================================
# Provision a new FFmpeg worker server from scratch.
#
# MVP target: Vultr High Performance AMD — Mumbai
#   4 vCPU / 8 GB RAM / 180 GB NVMe / Ubuntu 24.04 LTS
#
# The worker is STATELESS. It holds zero application data:
#   - Source segments are fetched from the media node (via HTTP) or R2
#   - All temp files live in WORK_DIR (/tmp/clippingtool) and are deleted after each job
#   - All outputs (clips, thumbnails, exports) are uploaded to Cloudflare R2
#   - The worker can be reprovisioned or replaced at any time without data loss
#
# Usage:
#   ./scripts/provision-worker.sh <server-ip> <region> [pool-type]
#
# Examples:
#   ./scripts/provision-worker.sh 139.84.134.22 ap-south-1           # Mumbai, all pools
#   ./scripts/provision-worker.sh 139.84.134.22 ap-south-1 copy      # copy pool only
#   ./scripts/provision-worker.sh 139.84.134.22 ap-south-1 cpu       # transcode pool only
#
# Prerequisites:
#   - SSH key-based access to root@<server-ip>
#   - Server running Ubuntu 24.04 LTS (Vultr, Hetzner, or any cloud)
# =============================================================================

set -euo pipefail

SERVER_IP="${1:?Usage: $0 <server-ip> <region> [pool-type]}"
REGION="${2:?Usage: $0 <server-ip> <region> [pool-type]}"
POOL_TYPE="${3:-all}"          # MVP default: "all" handles every job type
REPO_URL="${REPO_URL:-https://github.com/yourorg/clippingtool-worker}"

echo "==> Provisioning FFmpeg worker: ${SERVER_IP} (${REGION}, pool=${POOL_TYPE})"

ssh -o StrictHostKeyChecking=no "root@${SERVER_IP}" bash << REMOTE_SCRIPT
set -euo pipefail

echo "--- [1/7] OS hardening + package install"
export DEBIAN_FRONTEND=noninteractive
apt-get update -q
apt-get upgrade -y -q
apt-get install -y --no-install-recommends \
    curl git ca-certificates ufw \
    ffmpeg libavcodec-extra \
    jq unattended-upgrades \
    iostat sysstat

# Disable root SSH password login — key only
sed -i 's/^#\?PermitRootLogin.*/PermitRootLogin prohibit-password/' /etc/ssh/sshd_config
systemctl reload sshd

echo "--- [2/7] Firewall (workers have no inbound public ports)"
ufw --force reset
ufw default deny incoming
ufw default allow outgoing
ufw allow 22/tcp  # SSH only
# Workers only make outbound connections:
#   - BLPOP to Redis (outbound TCP)
#   - Fetch segments from media nodes (outbound HTTP)
#   - Upload to R2 (outbound HTTPS)
#   - POST status to Rust API (outbound HTTPS)
ufw --force enable

echo "--- [3/7] Verify FFmpeg"
ffmpeg -version | head -2
ffprobe -version | head -2

echo "--- [4/7] Create system user + temp workspace"
useradd --system --no-create-home --shell /bin/false clippingtool 2>/dev/null || true
mkdir -p /tmp/clippingtool
chown clippingtool:clippingtool /tmp/clippingtool
chmod 750 /tmp/clippingtool

# On NVMe instances, symlink /tmp/clippingtool to NVMe scratch for better I/O
# Vultr High Performance instances have the disk mounted at /dev/vda (root) with NVMe.
# If you have a separate NVMe partition, mount it and symlink here.
echo "    Temp workspace: /tmp/clippingtool ($(df -h /tmp | tail -1 | awk '{print \$4}') available)"

echo "--- [5/7] Install Rust + build worker"
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
source "\$HOME/.cargo/env"
rustup update stable

mkdir -p /opt/clippingtool
git clone ${REPO_URL} /opt/clippingtool/worker
chown -R clippingtool:clippingtool /opt/clippingtool

cd /opt/clippingtool/worker
source "\$HOME/.cargo/env"
cargo build --release
cp target/release/clippingtool-worker /usr/local/bin/clippingtool-worker
echo "    Binary: $(clippingtool-worker --version 2>/dev/null || echo 'installed')"

echo "--- [6/7] Configure .env"
cp /opt/clippingtool/worker/.env.example /opt/clippingtool/worker/.env
# Patch in the region and pool type from this script's arguments
sed -i "s|^WORKER_REGION=.*|WORKER_REGION=${REGION}|" /opt/clippingtool/worker/.env
sed -i "s|^WORKER_POOL_TYPE=.*|WORKER_POOL_TYPE=${POOL_TYPE}|" /opt/clippingtool/worker/.env
chown clippingtool:clippingtool /opt/clippingtool/worker/.env
chmod 600 /opt/clippingtool/worker/.env
echo "    Pool type: ${POOL_TYPE}"
echo "    Region: ${REGION}"

echo "--- [7/7] Install systemd unit"
# Create a minimal systemd unit if the repo doesn't include one
cat > /etc/systemd/system/clippingtool-worker.service << 'UNIT'
[Unit]
Description=ClippingTool FFmpeg worker
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=clippingtool
Group=clippingtool
WorkingDirectory=/opt/clippingtool/worker
EnvironmentFile=/opt/clippingtool/worker/.env
ExecStart=/usr/local/bin/clippingtool-worker
Restart=on-failure
RestartSec=10s
LimitNOFILE=65536
# Clean up temp files on start so stale files from a crash don't accumulate
ExecStartPre=/bin/sh -c 'find /tmp/clippingtool -type f -mmin +120 -delete 2>/dev/null; true'

[Install]
WantedBy=multi-user.target
UNIT

systemctl daemon-reload
systemctl enable clippingtool-worker

echo ""
echo "==> Worker provisioning complete on ${SERVER_IP}"
echo ""
echo "REQUIRED: fill in secrets before starting:"
echo "  nano /opt/clippingtool/worker/.env"
echo ""
echo "Secrets to fill in:"
echo "  WORKER_ID         = a unique name, e.g. mumbai-worker-01"
echo "  REDIS_URL         = rediss://:<password>@<upstash>.upstash.io:6379"
echo "  WORKER_API_TOKEN  = shared secret with the Rust API"
echo "  R2_ACCOUNT_ID     = Cloudflare account ID"
echo "  R2_ACCESS_KEY_ID  = R2 API token access key"
echo "  R2_SECRET_ACCESS_KEY = R2 API token secret"
echo "  R2_BUCKET_NAME    = clippingtool-prod"
echo ""
echo "Then start:"
echo "  systemctl start clippingtool-worker"
echo "  journalctl -u clippingtool-worker -f"
echo ""
echo "Scaling: to add a second worker, run this script again on a new server."
echo "No changes needed to Redis, the API, or existing workers."
REMOTE_SCRIPT

echo "==> SSH provisioning complete for ${SERVER_IP}"
