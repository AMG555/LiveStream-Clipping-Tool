# ─────────────────────────────────────────────────────────────────────────────
# clippingtool-media-node/agent/Dockerfile
#
# MediaMTX monitoring agent — multi-stage build.
#
# Stage 1 (builder): Compiles the Rust agent binary.
# Stage 2 (runtime): Debian Bookworm slim — minimal image.
#                    The agent is a lightweight sidecar alongside MediaMTX.
#
# Usage (from repo root):
#   docker build -t clippingtool-agent -f clippingtool-media-node/agent/Dockerfile .
# ─────────────────────────────────────────────────────────────────────────────

# ── Stage 1: Build ────────────────────────────────────────────────────────────
FROM rust:1-slim-bookworm AS builder

# Build dependencies: OpenSSL for reqwest TLS, pkg-config for linking
RUN apt-get update && apt-get install -y \
    pkg-config \
    libssl-dev \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /build

# ── Cache dependency compilation ──────────────────────────────────────────────
COPY clippingtool-media-node/agent/Cargo.toml  clippingtool-media-node/agent/Cargo.toml
COPY clippingtool-media-node/agent/Cargo.lock  clippingtool-media-node/agent/Cargo.lock

# Dummy main to compile deps without full source (maximises Docker layer cache)
RUN mkdir -p clippingtool-media-node/agent/src \
    && echo 'fn main() {}' > clippingtool-media-node/agent/src/main.rs

WORKDIR /build/clippingtool-media-node/agent

RUN cargo build --release || true
RUN rm -rf src

# ── Copy real source and compile ───────────────────────────────────────────────
COPY clippingtool-media-node/agent/src/ /build/clippingtool-media-node/agent/src/

RUN touch src/main.rs && cargo build --release

# ── Stage 2: Runtime ──────────────────────────────────────────────────────────
FROM debian:bookworm-slim AS runtime

# Runtime deps:
#   - ca-certificates: for HTTPS connections to the control plane API
#   - libssl3: OpenSSL runtime (reqwest TLS)
#   - curl: health check only
RUN apt-get update && apt-get install -y \
    ca-certificates \
    libssl3 \
    curl \
    && rm -rf /var/lib/apt/lists/*

# Create a non-root user for least-privilege execution
RUN useradd -r -u 10003 -g root clippingtool

WORKDIR /app

# Binary name must match [[bin]] name in Cargo.toml: "clippingtool-media-agent"
COPY --from=builder \
    /build/clippingtool-media-node/agent/target/release/clippingtool-media-agent \
    /app/clippingtool-media-agent

RUN chown -R clippingtool:root /app && chmod -R 550 /app

USER clippingtool

# Metrics/health server default port (configurable via METRICS_PORT env var)
EXPOSE 9998

# Health check against the agent's own /health endpoint
HEALTHCHECK --interval=15s --timeout=5s --start-period=20s --retries=3 \
    CMD curl -f http://localhost:${METRICS_PORT:-9998}/health || exit 1

ENTRYPOINT ["/app/clippingtool-media-agent"]
