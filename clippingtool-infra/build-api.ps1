#!/usr/bin/env pwsh
# build-api.ps1 — Two-phase API image build
#
# Phase 1: Build the Rust binary in the builder image (heavy, ~5min)
# Phase 2: Extract binary + copy into slim runtime image (fast, ~30s)
#
# Splits the build so the 3.9GB builder stage is committed and freed from
# Docker VM memory before the runtime stage starts — avoids OOM on 7.5GB VMs.

$ErrorActionPreference = "Stop"
$env:DOCKER_BUILDKIT = "0"

$ROOT = Split-Path $PSScriptRoot -Parent
$BUILD_VERSION = if ($args[0]) { $args[0] } else { "16" }

Write-Host "==> Phase 1: Building Rust binary (BUILD_VERSION=$BUILD_VERSION)..."
docker build `
  --build-arg BUILD_VERSION=$BUILD_VERSION `
  --target builder `
  -f "$ROOT\clippingtool-api\Dockerfile" `
  -t clippingtool-api-builder:latest `
  $ROOT

if ($LASTEXITCODE -ne 0) { Write-Error "Builder stage failed"; exit 1 }

Write-Host "==> Phase 1 complete. Extracting binary..."

# Create a throwaway container from the builder image to extract files
$cid = docker create clippingtool-api-builder:latest
New-Item -ItemType Directory -Force "$ROOT\clippingtool-api\bin" | Out-Null
docker cp "${cid}:/build/clippingtool-api/target/release/clippingtool-api" "$ROOT\clippingtool-api\bin\clippingtool-api"
docker rm $cid | Out-Null

Write-Host "==> Binary extracted."
# Keep builder image cached for fast incremental builds
# docker rmi clippingtool-api-builder:latest | Out-Null

Write-Host "==> Phase 2: Building runtime image..."
docker build `
  -f "$ROOT\clippingtool-api\Dockerfile.runtime" `
  -t clippingtool-infra-api:latest `
  $ROOT

if ($LASTEXITCODE -ne 0) { Write-Error "Runtime stage failed"; exit 1 }

Write-Host "==> Cleaning up extracted binary..."
Remove-Item "$ROOT\clippingtool-api\bin" -Recurse -Force -ErrorAction SilentlyContinue

Write-Host "==> Done. Image: clippingtool-infra-api:latest"
docker images clippingtool-infra-api:latest
