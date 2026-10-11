# Media node module interface.
#
# Provider-specific implementations:
#   providers/vultr/media-node/   ← MVP (Vultr Mumbai, 4 vCPU / 8 GB / 160 GB)
#   providers/hetzner/media-node/ ← Scale (Hetzner AX dedicated, 20+ channels)
#   providers/aws/media-node/     ← Cloud (EC2 c6i, managed network)
#
# MVP spec (Vultr Mumbai):
#   4 vCPU / 8 GB RAM / 160 GB NVMe / ~$48/month
#   CAPACITY_STREAMS=2, DVR_RETENTION_HOURS=12
#   Good for: 2 streams, 12h local NVMe rolling buffer (~65 GB), 12h–48h archived to Cloudflare R2
#
# Scale spec (Hetzner AX series):
#   12–24 cores / 64–128 GB RAM / 2x 1.92 TB NVMe
#   CAPACITY_STREAMS=15–20
#   Good for: 15–20+ channels per node
#
# Media nodes require:
#   - NVMe or fast SSD for DVR segment writes
#   - Public RTMP (port 1935), SRT (port 8890), and HLS (port 8888) exposure
#   - VPC segment read server (port 8085) for internal workers
#   - Outbound RTMP to YouTube/Facebook (ports 1935/443)
#   - MediaMTX API (port 9997) firewalled to localhost only
#
# DVR storage formula:
#   daily_GB = streams × bitrate_mbps × 0.125 × 86400 / 1000
#
# See docs/servers/media-node/DVR-STRATEGY.md for the full storage decision tree.
# See docs/servers/media-node/CAPACITY.md for stream capacity guidelines.
