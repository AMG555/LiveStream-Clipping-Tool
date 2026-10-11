# ─────────────────────────────────────────────────────────────────────────────
# clippingtool-api/Dockerfile
#
# Multi-stage build:
#   Stage 1 (builder): Compiles the Rust binary.
#   Stage 2 (runtime): Minimal Debian image with just the binary.
#
# Usage (from repo root):
#   BUILDKIT_SESSION_TIMEOUT=1800s docker compose build api
# ─────────────────────────────────────────────────────────────────────────────

# ── Stage 1: Build ────────────────────────────────────────────────────────────
FROM rust:1-slim-bookworm AS builder

RUN apt-get update && apt-get install -y \
    pkg-config \
    libssl-dev \
    curl \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /build

# Pre-bundle swagger-ui zip so utoipa-swagger-ui's build.rs doesn't download
COPY clippingtool-api/swagger-ui-v5.17.12.zip /tmp/swagger-ui.zip
ENV SWAGGER_UI_DOWNLOAD_URL=file:///tmp/swagger-ui.zip

# Copy manifests first for dep-layer caching
COPY clippingtool-types/Cargo.toml  clippingtool-types/Cargo.toml
COPY clippingtool-types/src/        clippingtool-types/src/
COPY clippingtool-api/Cargo.toml    clippingtool-api/Cargo.toml
COPY clippingtool-api/Cargo.loc[k]  clippingtool-api/Cargo.lock

# Dummy stubs so the dep-only compile succeeds
RUN mkdir -p clippingtool-api/src \
    && echo 'fn main() {}' > clippingtool-api/src/main.rs \
    && echo ''              > clippingtool-api/src/lib.rs

WORKDIR /build/clippingtool-api

# ── Compile ALL dependencies in one shot ─────────────────────────────────────
# CARGO_BUILD_JOBS=2 keeps each individual crate compile short.
# The || true lets the step succeed even if the dummy stubs cause link errors.
# This layer is cached until Cargo.toml changes.
RUN CARGO_PROFILE_RELEASE_LTO=thin \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=4 \
    CARGO_BUILD_JOBS=2 \
    cargo build --release || true

RUN rm -rf src

# ── Copy real source and compile the app crate ───────────────────────────────
COPY clippingtool-api/src/        /build/clippingtool-api/src/
COPY clippingtool-api/migrations/ /build/clippingtool-api/migrations/
RUN mkdir -p /build/clippingtool-api/.sqlx
COPY clippingtool-api/.sqlx/      /build/clippingtool-api/.sqlx/

ENV SQLX_OFFLINE=true
ENV DATABASE_URL=postgresql://unused

# Increment to bust the layer cache and force recompile of the app crate.
ARG BUILD_VERSION=17
RUN echo "build version: $BUILD_VERSION"

RUN find src -name "*.rs" -exec touch {} +

RUN CARGO_PROFILE_RELEASE_LTO=thin \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=4 \
    CARGO_BUILD_JOBS=2 \
    cargo build --release

# ── Stage 2: Runtime ──────────────────────────────────────────────────────────
FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y \
    ca-certificates \
    libssl3 \
    curl \
    && rm -rf /var/lib/apt/lists/*

RUN useradd -r -u 10001 -g root clippingtool

WORKDIR /app

COPY --from=builder /build/clippingtool-api/target/release/clippingtool-api /app/clippingtool-api
COPY --from=builder /build/clippingtool-api/migrations/ /app/migrations/

RUN chown -R clippingtool:root /app && chmod -R 550 /app

USER clippingtool

EXPOSE 8080

HEALTHCHECK --interval=10s --timeout=5s --start-period=30s --retries=5 \
    CMD curl -f http://localhost:8080/health || exit 1

ENTRYPOINT ["/app/clippingtool-api"]
