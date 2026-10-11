# clippingtool-media-node

MediaMTX live media plane configuration and Rust monitoring agent for ClippingTool.
Deploy this repo to every dedicated bare-metal media server.

See [Architecture — Media Plane](../clippingtool-docs/architecture/ARCHITECTURE.md#4-media-plane)
and [Capacity Planning](docs/CAPACITY-PLANNING.md).

---

## What runs on a media node

| Process | Binary | Purpose |
|---|---|---|
| MediaMTX | `/opt/mediamtx/mediamtx` | RTMP ingest, HLS playback, DVR, RTMP forwarding |
| ClippingTool agent | `/usr/local/bin/clippingtool-media-agent` | Registration, heartbeat, Prometheus metrics |

---

## Repo structure

```
config/
  mediamtx.yml.template        — MediaMTX config template (copy → mediamtx.yml, fill vars)
agent/
  Cargo.toml                   — Rust agent crate
  src/
    main.rs                    — Agent entry point
    config.rs                  — Env var config
    lifecycle.rs               — Registration, state transitions, SIGTERM handler
    heartbeat.rs               — Metric collection + control plane heartbeat
    mediamtx.rs                — MediaMTX API client
    outbox.rs                  — Durable SQLite WAL segment outbox
    r2_uploader.rs             — Direct R2 upload engine with token bucket throttle
    scanner.rs                 — NVMe disk to outbox reconciliation scanner
    disk_guard.rs              — 5-tier verified segment disk pressure guard
    read_server.rs             — Authenticated Axum segment read server (port 8085)
    clock.rs                   — Chrony NTP sub-second clock drift monitor
    credentials.rs             — Node-local stream key & SRT passphrase cache
    metrics_server.rs          — Prometheus /metrics endpoint
    system.rs                  — CPU/RAM/disk stats
scripts/
  nvme-setup.sh                — One-time NVMe partition, format, mount
systemd/
  mediamtx.service             — MediaMTX systemd unit
  clippingtool-agent.service   — Agent systemd unit
docs/
  CAPACITY-PLANNING.md         — How to benchmark and establish safe capacity
```

---

## Prerequisites

| Requirement | Notes |
|---|---|
| Debian 12 (bookworm) | Recommended OS |
| 2+ CPU cores, 32+ GB RAM | See capacity planning |
| Enterprise NVMe (2+ TB) | `/dev/nvme0n1` or similar |
| 1 Gbps network | Minimum for production |
| Rust 1.78+ | For building the agent |
| rclone | For R2 segment archival |

---

## Provisioning a new node (step by step)

See the full runbook: [RUNBOOK-add-media-node.md](../clippingtool-docs/runbooks/RUNBOOK-add-media-node.md)

Quick summary:

```bash
# 1. Run from clippingtool-infra
./scripts/provision-media-node.sh <server-ip> <region>

# 2. Configure .env on the server
ssh admin@<server-ip>
nano /opt/clippingtool/media-node/.env

# 3. Build and install the agent
cd /opt/clippingtool/media-node/agent
cargo build --release
sudo cp target/release/clippingtool-media-agent /usr/local/bin/

# 4. Set up NVMe
sudo ./scripts/nvme-setup.sh /dev/nvme0n1

# 5. Configure MediaMTX
sudo cp config/mediamtx.yml.template /opt/mediamtx/mediamtx.yml
# Edit /opt/mediamtx/mediamtx.yml — replace ${VARIABLE} placeholders

# 6. Enable and start services
sudo systemctl enable mediamtx clippingtool-agent clippingtool-cleanup.timer
sudo systemctl start mediamtx clippingtool-agent clippingtool-cleanup.timer

# 7. Verify
sudo systemctl status mediamtx clippingtool-agent
sudo journalctl -u clippingtool-agent -f
```

---

## Ports

| Port | Protocol | Visibility | Purpose |
|---|---|---|---|
| `1935` | TCP | Public | RTMP ingest |
| `8888` | TCP | Public | HLS playback |
| `9997` | TCP | Internal only | MediaMTX HTTP API (control plane access) |
| `9998` | TCP | Internal only | Prometheus metrics scraping |

---

## See also

- [MediaMTX deployment guide](docs/DEPLOYMENT.md) ← **start here for MediaMTX setup**
- [Capacity planning](docs/CAPACITY-PLANNING.md)
- [Add media node runbook](../clippingtool-docs/runbooks/RUNBOOK-add-media-node.md)
- [Drain media node runbook](../clippingtool-docs/runbooks/RUNBOOK-drain-media-node.md)
- [INTERFACES.md](INTERFACES.md)
