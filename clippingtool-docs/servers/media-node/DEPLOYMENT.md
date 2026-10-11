# Media Node — Deployment

---

## MVP server spec (Vultr Mumbai)

For 2 streams with 12-hour local NVMe DVR (and 12h–48h warm archive in Cloudflare R2) — **start here**:

```
Vultr High Performance AMD — Mumbai (vc2-4c-8gb)
─────────────────────────────────────────────────
CPU:       4 vCPU
RAM:       8 GB
Storage:   160 GB NVMe (12h local DVR buffer; 12h–48h archived in R2)
Network:   5 TB bandwidth / 1 Gbps
Cost:      ~$48/month
OS:        Ubuntu 24.04 LTS
```

Provision with one command:
```bash
./clippingtool-infra/scripts/provision-media-node.sh <server-ip> ap-south-1
```

Or with Terraform:
```bash
cd clippingtool-infra/terraform/providers/vultr/media-node
terraform apply -var="vultr_api_key=..." -var="ssh_key_id=..."
```

See [DVR-STRATEGY.md](DVR-STRATEGY.md) for storage math and scaling decisions.

---

## Server requirements (general)

### Hardware by tier

| Tier | CPU | RAM | NVMe | Network | Notes |
|---|---|---|---|---|---|
| **MVP (Vultr)** | 4 vCPU | 8 GB | 160 GB | 1 Gbps | 2 streams, 12h local NVMe + 48h R2 DVR ($48/mo) |
| Scale-up (Vultr) | 8 vCPU | 16 GB | 350 GB | 1 Gbps | 4–6 streams, 12h local DVR ($96/mo) |
| Scale (Vultr) | 16 vCPU | 32 GB | 640 GB | 1 Gbps | 10–20+ streams ($192/mo) |
| OS | — | — | — | — | Ubuntu 24.04 LTS |

### Port requirements

| Port | Protocol | Direction | Purpose |
|---|---|---|---|
| 1935 | TCP | Inbound (from broadcaster) | RTMP ingest |
| 8890 | UDP | Inbound (from broadcaster) | SRT ingest |
| 8888 | TCP | Inbound (from internal network) | HLS playback |
| 9997 | TCP | Inbound (localhost only) | MediaMTX HTTP API (never expose to internet) |
| 9998 | TCP | Inbound (monitoring only) | Media agent metrics |
| 443 | TCP | Outbound | YouTube / Facebook RTMP (via TLS) |

**Security:** Expose only ports 1935 and 8888 to the internet. Port 9997 (MediaMTX API)
must be firewalled to the control plane's IP only. Port 9998 metrics should be accessible
only to your monitoring system.

---

## Installation

### 1. Install MediaMTX

```bash
# Download latest MediaMTX binary
MEDIAMTX_VERSION=1.9.0
wget https://github.com/bluenviron/mediamtx/releases/download/v${MEDIAMTX_VERSION}/mediamtx_v${MEDIAMTX_VERSION}_linux_amd64.tar.gz
tar xzf mediamtx_v${MEDIAMTX_VERSION}_linux_amd64.tar.gz
sudo mv mediamtx /usr/local/bin/mediamtx
sudo chmod +x /usr/local/bin/mediamtx
```

### 2. Create recording directory on NVMe

```bash
sudo mkdir -p /mnt/nvme/recordings
sudo chown -R mediamtx:mediamtx /mnt/nvme/recordings
```

### 3. Install MediaMTX configuration

Copy `clippingtool-infra/configs/mediamtx-prod.yml` to `/etc/mediamtx/mediamtx.yml`.
Edit to set your stream credentials and forwarding destinations.

Key settings in `mediamtx.yml`:

```yaml
# Recording path — must be on NVMe
record: yes
recordPath: /mnt/nvme/recordings/%path/%Y-%m-%dT%H-%M-%S.ts
recordSegmentDuration: 60s       # 1-minute segments for efficient clip extraction
recordDeleteAfter: 0s            # Never auto-delete — let the archiver job manage this

# API — bind to localhost only
api: yes
apiAddress: 127.0.0.1:9997

# RTMP ingest
rtmp: yes
rtmpAddress: :1935

# HLS playback
hls: yes
hlsAddress: :8888
```

### 4. Create systemd unit for MediaMTX

```bash
sudo tee /etc/systemd/system/mediamtx.service > /dev/null <<'EOF'
[Unit]
Description=MediaMTX media server
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=mediamtx
Group=mediamtx
ExecStart=/usr/local/bin/mediamtx /etc/mediamtx/mediamtx.yml
Restart=on-failure
RestartSec=5s
LimitNOFILE=1000000

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable mediamtx
sudo systemctl start mediamtx
```

### 5. Deploy the media agent

```bash
# Build from source
cd clippingtool-media-node/agent
cargo build --release
sudo cp target/release/clippingtool-agent /usr/local/bin/

# Or use the Docker image
docker pull clippingtool/media-agent:latest
```

### 6. Configure the media agent

Copy `clippingtool-infra/servers/media-node/.env.example` to `/etc/clippingtool/media-agent.env`.

```bash
NODE_NAME=mtx-eu-01               # Unique name for this node
NODE_REGION=eu-west-1             # Region label (matches DEFAULT_REGION in API config)
NODE_COUNTRY=DE                   # ISO country code
CAPACITY_STREAMS=20               # Max simultaneous streams (tune per benchmark)
PROVIDER=mediamtx
CONTROL_PLANE_URL=https://api.clippingtool.com
NODE_API_TOKEN=<secure-token>     # Shared secret with control plane
MEDIAMTX_API_URL=http://127.0.0.1:9997
RTMP_PORT=1935
HLS_PORT=8888
HEARTBEAT_INTERVAL_SECS=15
METRICS_PORT=9998
RECORDING_PATH=/mnt/nvme/recordings
```

### 7. Create systemd unit for media agent

```bash
sudo tee /etc/systemd/system/clippingtool-agent.service > /dev/null <<'EOF'
[Unit]
Description=ClippingTool media node agent
After=mediamtx.service
Requires=mediamtx.service

[Service]
Type=simple
User=mediamtx
Group=mediamtx
EnvironmentFile=/etc/clippingtool/media-agent.env
ExecStart=/usr/local/bin/clippingtool-agent
Restart=on-failure
RestartSec=10s

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable clippingtool-agent
sudo systemctl start clippingtool-agent
```

---

## Verification

### Check MediaMTX is running

```bash
systemctl status mediamtx
curl -s http://127.0.0.1:9997/v3/config/global/get | jq .
```

### Check the agent registered

```bash
# The agent logs its registration at startup:
journalctl -u clippingtool-agent -n 50

# Verify the node appears in the control plane:
curl -H "Authorization: Bearer <token>" \
  https://api.clippingtool.com/v1/admin/media-nodes | jq '.data[] | .name'
```

### Test RTMP ingest

```bash
# Push a test stream using ffmpeg:
ffmpeg -re -f lavfi -i testsrc2=size=1280x720:rate=30 \
  -f lavfi -i sine=frequency=1000 \
  -c:v libx264 -preset veryfast -b:v 2000k \
  -c:a aac -b:a 128k \
  -f flv "rtmp://localhost:1935/live/test-stream-key"

# Verify recording segments appear:
ls -la /mnt/nvme/recordings/test-stream-key/
```

---

## Adding a second media node

Adding nodes is purely additive:

1. Provision new server (follow steps 1–7 above)
2. Use a different `NODE_NAME` (e.g. `mtx-eu-02`)
3. The agent registers itself with the control plane at startup
4. The scheduler begins assigning new streams to this node immediately
5. Existing streams on other nodes are not affected

No changes needed to:
- The control plane
- Existing media nodes
- The database (the node row is created by the agent)
- Redis

---

## Security hardening

```bash
# Firewall: expose only RTMP and HLS
ufw allow 1935/tcp   # RTMP ingest
ufw allow 8888/tcp   # HLS playback (internal only if no public preview)
ufw deny  9997/tcp   # MediaMTX API — localhost only (already bound to 127.0.0.1)
ufw deny  9998/tcp   # Metrics — allow only monitoring IP

# MediaMTX API: never expose to internet
# The agent connects to 127.0.0.1:9997 — this should never be routable externally
```
