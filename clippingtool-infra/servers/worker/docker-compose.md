# Production docker-compose — Worker Server

Save as `clippingtool-infra/servers/worker/docker-compose.yml`

```yaml
# =============================================================================
# Processing Plane Server — docker-compose.yml
#
# Deploy on: dedicated worker server(s) — Vultr/Hetzner bare metal or VPS
# Services:  FFmpeg worker processes (one per pool type, all talking to shared Redis)
#
# MVP configuration: single server running WORKER_POOL_TYPE=all, MAX_CONCURRENCY=4
# Scale: add more servers or split pool types as queue depth grows
#
# Redis and the control plane API are external services.
# Connect via REDIS_URL and CONTROL_PLANE_URL environment variables.
#
# Usage:
#   cp .env.example .env && nano .env
#   docker compose up -d
# =============================================================================

version: "3.9"

networks:
  ct-worker:
    driver: bridge

services:

  # ── MVP: single all-purpose worker ─────────────────────────────────────────
  # Consumes all queues. Replace with pool-specific workers as load grows.
  worker-01:
    image: ghcr.io/yourorg/clippingtool-worker:${VERSION:-latest}
    container_name: ct-worker-01
    restart: always
    env_file: .env
    environment:
      WORKER_ID:           "worker-01-${HOSTNAME:-unknown}"
      WORKER_POOL_TYPE:    "${WORKER_POOL_TYPE:-all}"
      CONCURRENCY_CLIP_COPY:  "${CONCURRENCY_CLIP_COPY:-10}"
      CONCURRENCY_TRANSCODE:  "${CONCURRENCY_TRANSCODE:-4}"
      CONCURRENCY_THUMBNAIL:  "${CONCURRENCY_THUMBNAIL:-4}"
      WORK_DIR:            /tmp/clippingtool
      RUST_LOG:            info,clippingtool_worker=info
    volumes:
      # Named scratch volume so jobs survive container restarts (during drain)
      - worker-scratch:/tmp/clippingtool
    networks:
      - ct-worker
    logging:
      driver: json-file
      options:
        max-size: "100m"
        max-file: "5"
    deploy:
      resources:
        limits:
          # 4 vCPU / 8 GB — Vultr standard worker spec
          cpus: "4.0"
          memory: 7G
        reservations:
          memory: 1G
    # Graceful shutdown: give 120s for in-flight FFmpeg jobs to complete
    stop_grace_period: 120s

  # ── Optional: dedicated copy worker (scale independently) ──────────────────
  # Uncomment when clip-copy queue depth consistently exceeds 20
  # worker-copy:
  #   image: ghcr.io/yourorg/clippingtool-worker:${VERSION:-latest}
  #   container_name: ct-worker-copy
  #   restart: always
  #   env_file: .env
  #   environment:
  #     WORKER_ID:           "worker-copy-${HOSTNAME:-unknown}"
  #     WORKER_POOL_TYPE:    copy
  #     CONCURRENCY_CLIP_COPY: "20"
  #     WORK_DIR:            /tmp/clippingtool
  #   volumes:
  #     - worker-scratch:/tmp/clippingtool
  #   networks:
  #     - ct-worker
  #   stop_grace_period: 120s

  # ── Optional: dedicated CPU transcode worker ────────────────────────────────
  # worker-cpu:
  #   image: ghcr.io/yourorg/clippingtool-worker:${VERSION:-latest}
  #   container_name: ct-worker-cpu
  #   restart: always
  #   env_file: .env
  #   environment:
  #     WORKER_ID:           "worker-cpu-${HOSTNAME:-unknown}"
  #     WORKER_POOL_TYPE:    cpu
  #     CONCURRENCY_TRANSCODE: "4"
  #     WORK_DIR:            /tmp/clippingtool
  #   volumes:
  #     - worker-scratch:/tmp/clippingtool
  #   networks:
  #     - ct-worker
  #   deploy:
  #     resources:
  #       limits:
  #         cpus: "4.0"
  #         memory: 7G
  #   stop_grace_period: 120s

volumes:
  worker-scratch:
    driver: local
    driver_opts:
      type: none
      o: bind
      # Bind to NVMe scratch path on the host for fast I/O
      device: /mnt/nvme/worker-scratch
```

## Required `.env` variables

```bash
# Connection
REDIS_URL=rediss://:<password>@<redis-host>:6380
CONTROL_PLANE_URL=https://api.clippingtool.com
WORKER_API_TOKEN=<from openssl rand -hex 32>

# R2 storage (same bucket as API)
R2_ACCOUNT_ID=your-account-id
R2_ACCESS_KEY_ID=your-key-id
R2_SECRET_ACCESS_KEY=your-secret-key
R2_BUCKET_NAME=clippingtool-media

# Tuning (override defaults)
WORKER_POOL_TYPE=all
CONCURRENCY_CLIP_COPY=10
CONCURRENCY_TRANSCODE=4
CONCURRENCY_THUMBNAIL=4
```

## NVMe scratch directory setup

```bash
# On the worker server — run once at provision time:
mkdir -p /mnt/nvme/worker-scratch
chmod 777 /mnt/nvme/worker-scratch
```

See `clippingtool-docs/servers/processing/DEPLOYMENT.md` for full setup.
