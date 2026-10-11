# clippingtool-worker

FFmpeg processing worker for ClippingTool. Consumes jobs from Redis queues, executes
FFmpeg commands, uploads outputs to Cloudflare R2, and reports completion to the
control plane API.

See [Architecture](../clippingtool-docs/architecture/ARCHITECTURE.md#17-ffmpeg-worker-cluster)
for the full processing plane design.

---

## What this worker does

- Consumes from 5 Redis queues: `clip-copy`, `clip-transcode`, `thumbnail`, `media-processing`, `publishing`
- Executes FFmpeg as a child process per job (not as a persistent daemon)
- Uploads outputs to Cloudflare R2
- Reports job completion to the control plane API
- Registers with the control plane on startup
- Sends heartbeat every 30 seconds
- Gracefully drains in-flight jobs on SIGTERM

## Queue routing

| Queue | Job type | CPU usage | Concurrency |
|---|---|---|---|
| `clip-copy` | Stream copy, concat | Low (I/O bound) | Up to 20 |
| `clip-transcode` | Full re-encode | High (CPU bound) | Up to 4 per server |
| `thumbnail` | Frame extraction | Low | Up to 10 |
| `media-processing` | General batch ops | Medium | Up to 5 |
| `publishing` | RTMP push control | Negligible | Up to 10 |

---

## Prerequisites

| Tool | Version |
|---|---|
| Rust | 1.78+ |
| FFmpeg | 6.0+ with H.264, H.265, AAC |
| Docker | 24+ |

Install FFmpeg:
```bash
sudo ./scripts/install-ffmpeg.sh
```

---

## Local development

```bash
git clone https://github.com/yourorg/clippingtool-worker
cd clippingtool-worker
git clone https://github.com/yourorg/clippingtool-types ../clippingtool-types

cp .env.example .env
# Edit .env with local Redis, R2, and control plane values

cargo run
```

---

## Commands

| Command | Description |
|---|---|
| `cargo run` | Start worker (dev mode) |
| `cargo build --release` | Production build |
| `cargo test` | Run tests |
| `cargo clippy -- -D warnings` | Lint |

---

## Production deployment

```bash
# Using systemd
sudo cp systemd/clippingtool-worker.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable clippingtool-worker
sudo systemctl start clippingtool-worker
sudo journalctl -u clippingtool-worker -f
```

---

## Scaling

Each additional worker server:
1. Receives the same repo + `.env` configuration
2. Gets a unique `WORKER_ID` (e.g. `ff-eu-west-02`)
3. Registers automatically with the control plane on startup

No changes to any other component are needed. Redis distributes jobs to all registered workers.

---

## See also

- [Add FFmpeg worker runbook](../clippingtool-docs/runbooks/RUNBOOK-add-ffmpeg-worker.md)
- [Drain FFmpeg worker runbook](../clippingtool-docs/runbooks/RUNBOOK-drain-ffmpeg-worker.md)
- [INTERFACES.md](INTERFACES.md)
- [CONTRIBUTING.md](CONTRIBUTING.md)
