#!/usr/bin/env bash
# =============================================================================
# Provision a new MediaMTX media node from scratch.
#
# MVP target: Vultr High Performance AMD — Mumbai (~$48/month)
#   4 vCPU / 8 GB RAM / 160 GB NVMe / Ubuntu 24.04 LTS
#
# Tiered DVR policy:
#   12-hour local NVMe rolling window (~65 GB for 2 streams @ 6 Mbps)
#   Leaves ~95 GB free space for OS and buffers (40% disk utilization)
#   Segments older than 12h archived to Cloudflare R2 for up to 48h total DVR window.
#   Start with CAPACITY_STREAMS=2, benchmark and adjust.
#
# This script:
#   1. Hardens the OS
#   2. Installs and configures MediaMTX
#   3. Formats and mounts the NVMe for DVR recording
#   4. Builds and installs the ClippingTool media agent
#   5. Sets up systemd services
#
# Usage:
#   ./scripts/provision-media-node.sh <server-ip> <region> [node-name]
#
# Examples:
#   ./scripts/provision-media-node.sh 139.84.134.22 ap-south-1
#   ./scripts/provision-media-node.sh 139.84.134.22 ap-south-1 mumbai-mtx-02
#
# Prerequisites:
#   - SSH key-based access to root@<server-ip>
#   - Server running Ubuntu 24.04 LTS (Vultr, Hetzner, or any cloud)
#   - The root NVMe disk is at /dev/vda (Vultr) or /dev/nvme0n1 (Hetzner/bare-metal)
#     Adjust NVME_DEVICE below if different.
# =============================================================================

set -euo pipefail

SERVER_IP="${1:?Usage: $0 <server-ip> <region> [node-name]}"
REGION="${2:?Usage: $0 <server-ip> <region> [node-name]}"
NODE_SEQ="${3:-01}"
NODE_NAME="$(echo "${REGION}" | tr '/' '-')-mtx-${NODE_SEQ}"
MEDIAMTX_VERSION="${MEDIAMTX_VERSION:-v1.9.0}"
REPO_URL="${REPO_URL:-https://github.com/yourorg/clippingtool-media-node}"

# NVMe device — adjust for your provider:
#   Vultr VPS:      /dev/vda  (root disk, no separate NVMe)
#   Hetzner bare:   /dev/nvme0n1
#   AWS EC2:        /dev/nvme1n1 (secondary EBS)
# For Vultr VPS we use a partition of the root disk, not a separate device.
NVME_DEVICE="${NVME_DEVICE:-/dev/vda}"
RECORDING_DIR="/mnt/nvme/recordings"

echo "==> Provisioning MediaMTX node: ${SERVER_IP} (${REGION}, name=${NODE_NAME})"

ssh -o StrictHostKeyChecking=no "root@${SERVER_IP}" bash << REMOTE_SCRIPT
set -euo pipefail

echo "--- [1/8] OS hardening + package install"
export DEBIAN_FRONTEND=noninteractive
apt-get update -q
apt-get upgrade -y -q
apt-get install -y --no-install-recommends \
    curl wget git ca-certificates ufw \
    jq unattended-upgrades \
    iostat sysstat nload \
    chrony \
    rclone

# Disable root SSH password login — key only
sed -i 's/^#\?PermitRootLogin.*/PermitRootLogin prohibit-password/' /etc/ssh/sshd_config
systemctl reload sshd
systemctl enable --now chrony

echo "--- [2/8] Firewall"
ufw --force reset
ufw default deny incoming
ufw default allow outgoing
ufw allow 22/tcp    # SSH
ufw allow 1935/tcp  # RTMP ingest (broadcasters push here)
ufw allow 8890/udp  # SRT ingest  (broadcasters push here — SRT uses UDP)
ufw allow 8888/tcp  # HLS playback (internal preview)
ufw allow 8085/tcp  # VPC segment read server (internal workers)
# Port 9997 (MediaMTX API) is NOT opened — agent uses localhost:9997 only
# Port 9998 (metrics) — open only from monitoring IP if needed:
# ufw allow from <monitoring-ip> to any port 9998 proto tcp
ufw --force enable

echo "--- [3/8] Create system users"
useradd --system --no-create-home --shell /bin/false mediamtx 2>/dev/null || true
useradd --system --no-create-home --shell /bin/false clippingtool 2>/dev/null || true

echo "--- [4/8] Set up recording directory"
# For Vultr VPS: recordings live on the root NVMe partition (no separate device)
# The 350 GB plan has all space on /dev/vda mounted at /
# We create a dedicated directory on the same disk with quota enforcement done
# by the archiver (24h DVR policy).
mkdir -p ${RECORDING_DIR}
chown -R mediamtx:mediamtx ${RECORDING_DIR}
echo "    Recording directory: ${RECORDING_DIR}"
echo "    Available space: \$(df -h ${RECORDING_DIR} | tail -1 | awk '{print \$4}')"

# For Hetzner bare-metal with separate NVMe (uncomment and adjust):
# echo "--- Setting up dedicated NVMe (Hetzner)"
# mkfs.ext4 -L nvme-recordings ${NVME_DEVICE}
# mkdir -p ${RECORDING_DIR}
# echo "LABEL=nvme-recordings ${RECORDING_DIR} ext4 defaults,noatime 0 0" >> /etc/fstab
# mount ${RECORDING_DIR}
# chown -R mediamtx:mediamtx ${RECORDING_DIR}

echo "--- [5/8] Install MediaMTX ${MEDIAMTX_VERSION}"
ARCH=\$(uname -m | sed 's/x86_64/amd64/;s/aarch64/arm64/')
wget -q "https://github.com/bluenviron/mediamtx/releases/download/${MEDIAMTX_VERSION}/mediamtx_${MEDIAMTX_VERSION}_linux_\${ARCH}.tar.gz" \
     -O /tmp/mediamtx.tar.gz
mkdir -p /opt/mediamtx
tar -xzf /tmp/mediamtx.tar.gz -C /opt/mediamtx
chmod +x /opt/mediamtx/mediamtx
chown -R mediamtx:mediamtx /opt/mediamtx
rm /tmp/mediamtx.tar.gz
echo "    MediaMTX version: \$(/opt/mediamtx/mediamtx --version 2>/dev/null || echo 'installed')"

echo "--- [6/8] Configure MediaMTX"
mkdir -p /etc/mediamtx
cat > /etc/mediamtx/mediamtx.yml << 'MEDIAMTX_CONFIG'
# ClippingTool MediaMTX production config
# Generated by provision-media-node.sh

logLevel: info
logDestinations: [stdout]

# HTTP API — localhost only, never expose to internet
api: yes
apiAddress: 127.0.0.1:9997

# RTMP ingest
rtmp: yes
rtmpAddress: :1935

# SRT ingest — same path naming as RTMP: live/<stream_key>
# Encoder URL: srt://<host>:8890?streamid=live/<stream_key>
srt: yes
srtAddress: :8890

# HLS playback (internal preview)
hls: yes
hlsAddress: :8888
hlsSegmentDuration: 2s
hlsSegmentCount: 7

# DVR recording — 4-second keyframe-aligned segments for fast seeking & deterministic archiving
record: yes
recordPath: /mnt/nvme/recordings/%path/%Y-%m-%dT%H-%M-%S.ts
recordSegmentDuration: 4s
recordDeleteAfter: 0s   # Never auto-delete; autonomous media-agent manages 12h local buffer

pathDefaults:
  record: yes
  # MUST be mpegts — clip-copy jobs use ffmpeg concat with raw .ts segments.
  # fmp4 requires moof/mdat re-boxing which breaks stream copy.
  recordFormat: mpegts

paths:
  live/**:
    record: yes
    recordFormat: mpegts
    recordPath: /mnt/nvme/recordings/%path/%Y-%m-%dT%H-%M-%S.ts
MEDIAMTX_CONFIG
chown mediamtx:mediamtx /etc/mediamtx/mediamtx.yml

echo "--- [7/8] Install systemd unit for MediaMTX"
cat > /etc/systemd/system/mediamtx.service << 'UNIT'
[Unit]
Description=MediaMTX media server
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=mediamtx
Group=mediamtx
ExecStart=/opt/mediamtx/mediamtx /etc/mediamtx/mediamtx.yml
Restart=on-failure
RestartSec=5s
LimitNOFILE=1000000

[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable mediamtx

echo "--- [8/8] Clone and build the media agent"
mkdir -p /opt/clippingtool
git clone ${REPO_URL} /opt/clippingtool/media-node
chown -R clippingtool:clippingtool /opt/clippingtool

# Install Rust for building the agent
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
source "\$HOME/.cargo/env"
rustup update stable

cd /opt/clippingtool/media-node/agent
source "\$HOME/.cargo/env"
cargo build --release
cp target/release/clippingtool-media-agent /usr/local/bin/

# Configure the agent .env
cp /opt/clippingtool/media-node/.env.example /opt/clippingtool/media-node/.env
sed -i "s|^NODE_NAME=.*|NODE_NAME=${NODE_NAME}|" /opt/clippingtool/media-node/.env
sed -i "s|^NODE_REGION=.*|NODE_REGION=${REGION}|" /opt/clippingtool/media-node/.env
sed -i "s|^RECORDING_PATH=.*|RECORDING_PATH=${RECORDING_DIR}|" /opt/clippingtool/media-node/.env
chown clippingtool:clippingtool /opt/clippingtool/media-node/.env
chmod 600 /opt/clippingtool/media-node/.env

# Install agent systemd unit
cat > /etc/systemd/system/clippingtool-agent.service << 'AGENT_UNIT'
[Unit]
Description=ClippingTool media node agent
After=mediamtx.service
Requires=mediamtx.service

[Service]
Type=simple
User=clippingtool
Group=clippingtool
EnvironmentFile=/opt/clippingtool/media-node/.env
ExecStart=/usr/local/bin/clippingtool-media-agent
Restart=on-failure
RestartSec=10s

[Install]
WantedBy=multi-user.target
AGENT_UNIT
systemctl daemon-reload
systemctl enable clippingtool-agent

echo ""
echo "==> Media node provisioning complete on ${SERVER_IP}"
echo ""
echo "REQUIRED: fill in secrets before starting:"
echo "  nano /opt/clippingtool/media-node/.env"
echo ""
echo "Secrets to fill in:"
echo "  NODE_API_TOKEN      = shared secret with the Rust API  (openssl rand -hex 32)"
echo "  MEDIAMTX_API_TOKEN  = MediaMTX API auth token (set same in /etc/mediamtx/mediamtx.yml)"
echo "  CONTROL_PLANE_URL   = https://api.clippingtool.com"
echo ""
echo "Node identity already set:"
echo "  NODE_NAME    = ${NODE_NAME}"
echo "  NODE_REGION  = ${REGION}"
echo "  RECORDING_PATH = ${RECORDING_DIR}"
echo ""
echo "Then start services:"
echo "  systemctl start mediamtx"
echo "  systemctl start clippingtool-agent"
echo "  journalctl -u mediamtx -f"
echo "  journalctl -u clippingtool-agent -f"
echo ""
echo "Verify MediaMTX API:"
echo "  curl -s http://127.0.0.1:9997/v3/config/global/get | jq .rtmp"
echo ""
echo "Run benchmark to establish CAPACITY_STREAMS:"
echo "  ./scripts/benchmark-media-node.sh 5 120   # test 5 streams for 2 minutes"
echo "  Set CAPACITY_STREAMS to 70% of the stream count where CPU/disk stayed healthy."
echo ""
echo "Full guide: docs/servers/media-node/DEPLOYMENT.md"
REMOTE_SCRIPT

echo "==> SSH provisioning complete for ${SERVER_IP}"
