# Media Node — Configuration Reference

---

## MediaMTX configuration

Full reference: https://github.com/bluenviron/mediamtx#configuration

Key settings for ClippingTool production deployment:

```yaml
# mediamtx.yml — production settings

###############################################################################
# Logging
###############################################################################
logLevel: info           # debug / info / warn / error
logDestinations: [stdout]

###############################################################################
# API (internal only — bind to localhost)
###############################################################################
api: yes
apiAddress: 127.0.0.1:9997    # NEVER 0.0.0.0 — only agent/localhost

###############################################################################
# RTMP ingest
###############################################################################
rtmp: yes
rtmpAddress: :1935
rtmpEncryption: no             # TLS optional; Cloudflare handles TLS termination
# rtmpServerKey: /path/to/key.pem
# rtmpServerCert: /path/to/cert.pem

###############################################################################
# HLS playback
###############################################################################
hls: yes
hlsAddress: :8888
hlsAlwaysRemuxMuxer: no
hlsSegmentCount: 7             # Segments in playlist
hlsSegmentDuration: 2s         # 2-second HLS segments
hlsPartDuration: 200ms         # For low-latency HLS
hlsSegmentMaxSize: 50MB

###############################################################################
# Recording (DVR rolling buffer on NVMe)
###############################################################################
record: yes
recordPath: /mnt/nvme/recordings/%path/%Y-%m-%dT%H-%M-%S.ts
recordSegmentDuration: 60s     # 1-minute segments
recordDeleteAfter: 0s          # Never auto-delete — archiver job manages this

###############################################################################
# Stream paths
###############################################################################
# Default path configuration applied to all live/* paths
pathDefaults:
  # Record all streams by default
  record: yes

  # Require publisher auth
  publishUser: any
  publishPass: ""              # Set per-stream via API or leave for pre-shared key

  # Prevent public playback without auth
  readUser: any
  readPass: ""

paths:
  # All live streams use path live/<stream-key>
  live/**:
    record: yes
    recordPath: /mnt/nvme/recordings/%path/%Y-%m-%dT%H-%M-%S.ts
```

---

## Media agent configuration

All configuration is via environment variables. Copy `.env.example` from
`clippingtool-infra/servers/media-node/.env.example`.

| Variable | Required | Default | Description |
|---|---|---|---|
| `NODE_NAME` | ✅ | — | Unique name for this node (e.g. `mtx-eu-01`) |
| `NODE_REGION` | ✅ | — | Region label (e.g. `eu-west-1`) |
| `NODE_COUNTRY` | No | `""` | ISO 3166-1 alpha-2 country code |
| `CAPACITY_STREAMS` | ✅ | — | Max active streams before scheduler stops assigning |
| `PROVIDER` | No | `mediamtx` | Media provider type (only `mediamtx` supported) |
| `CONTROL_PLANE_URL` | ✅ | — | Base URL of Rust API (e.g. `https://api.clippingtool.com`) |
| `NODE_API_TOKEN` | ✅ | — | Shared secret for authenticating with the control plane |
| `MEDIAMTX_API_URL` | No | `http://127.0.0.1:9997` | MediaMTX HTTP API URL |
| `RTMP_PORT` | No | `1935` | RTMP port to advertise to the control plane |
| `HLS_PORT` | No | `8888` | HLS port to advertise |
| `HEARTBEAT_INTERVAL_SECS` | No | `15` | How often to POST heartbeat |
| `METRICS_PORT` | No | `9998` | Port for Prometheus metrics |
| `RECORDING_PATH` | No | `/recordings` | Path to scan for new `.ts` segments |

### NODE_API_TOKEN

This token is used in `Authorization: Bearer <token>` when the agent calls the
control plane API. It must match the `NODE_API_TOKEN` expected by the control
plane's node registration and heartbeat endpoints.

Generate securely:
```bash
openssl rand -hex 32
```

Store in the node's systemd unit `EnvironmentFile` or a secrets manager.
Never commit to version control.

---

## Firewall rules

```bash
# Allow inbound from anywhere:
ufw allow 1935/tcp   # RTMP ingest (broadcasters push here)

# Allow inbound from internal network only (or specific load balancer IP):
ufw allow from <internal-cidr> to any port 8888 proto tcp  # HLS

# Block MediaMTX API from all external IPs — localhost only:
ufw deny in on eth0 to any port 9997 proto tcp

# Allow metrics port only from monitoring system:
ufw allow from <monitoring-ip> to any port 9998 proto tcp
```

---

## NVMe mount configuration

```bash
# /etc/fstab — mount NVMe with optimised settings
UUID=<nvme-uuid>  /mnt/nvme  ext4  defaults,noatime,data=ordered  0 0
```

For high-throughput recording, consider:
```bash
# Set I/O scheduler to none (NVMe manages its own queue)
echo none > /sys/block/nvme0n1/queue/scheduler

# Increase read-ahead for large sequential reads (FFmpeg clip extraction)
blockdev --setra 4096 /dev/nvme0n1
```
