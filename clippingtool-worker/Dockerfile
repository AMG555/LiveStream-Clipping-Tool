# ─────────────────────────────────────────────────────────────────────────────
# clippingtool-worker/Dockerfile
#
# FFmpeg processing worker — multi-stage build.
#
# Stage 1 (builder): Compiles the Rust worker binary.
# Stage 2 (runtime): Debian Bookworm with FFmpeg installed.
#                    FFmpeg is a runtime dependency (not a compile-time dep)
#                    so it goes in the runtime stage only.
#
# Usage:
#   docker build -t clippingtool-worker -f clippingtool-worker/Dockerfile .
# ─────────────────────────────────────────────────────────────────────────────

# ── Stage 1: Build ────────────────────────────────────────────────────────────
FROM rust:1-slim-bookworm AS builder

RUN apt-get update && apt-get install -y \
    pkg-config \
    libssl-dev \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /build

# Cache deps
COPY clippingtool-types/Cargo.toml  clippingtool-types/Cargo.toml
COPY clippingtool-types/src/        clippingtool-types/src/

COPY clippingtool-worker/Cargo.toml clippingtool-worker/Cargo.toml
COPY clippingtool-worker/Cargo.lock clippingtool-worker/Cargo.lock

RUN mkdir -p clippingtool-worker/src && echo 'fn main() {}' > clippingtool-worker/src/main.rs

WORKDIR /build/clippingtool-worker

RUN cargo build --release || true
RUN rm -rf src

COPY clippingtool-worker/src/ /build/clippingtool-worker/src/
RUN touch src/main.rs && cargo build --release

# ── Stage 2: Runtime ──────────────────────────────────────────────────────────
FROM debian:bookworm-slim AS runtime

# Install runtime dependencies including FFmpeg
RUN apt-get update && apt-get install -y \
    ca-certificates \
    libssl3 \
    curl \
    # FFmpeg — core video processing runtime
    ffmpeg \
    && rm -rf /var/lib/apt/lists/*

# Create non-root user
RUN useradd -r -u 10002 -g root clippingtool

WORKDIR /app

# Create temp directory for FFmpeg processing
RUN mkdir -p /tmp/clippingtool && chown clippingtool:root /tmp/clippingtool

COPY --from=builder /build/clippingtool-worker/target/release/clippingtool-worker /app/clippingtool-worker

RUN chown -R clippingtool:root /app && chmod -R 550 /app

USER clippingtool

# Health check — verify the worker process is running (kill -0 1 checks PID 1 is alive,
# works on minimal images that don't ship pgrep)
HEALTHCHECK --interval=30s --timeout=10s --start-period=15s --retries=3 \
    CMD kill -0 1 || exit 1

ENTRYPOINT ["/app/clippingtool-worker"]
