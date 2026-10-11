#!/usr/bin/env bash
# Delete recording segments older than DVR_RETENTION_HOURS from local NVMe.
# Run on a systemd timer (every 15 minutes).
#
# Environment variables (from .env via EnvironmentFile):
#   NVME_MOUNT_PATH       — NVMe mount path (default: /data)
#   DVR_RETENTION_HOURS   — Retention window in hours (default: 12)

set -euo pipefail

NVME_MOUNT_PATH="${NVME_MOUNT_PATH:-/data}"
DVR_RETENTION_HOURS="${DVR_RETENTION_HOURS:-12}"
RECORDINGS_DIR="${NVME_MOUNT_PATH}/recordings"

echo "==> cleanup-segments: retention=${DVR_RETENTION_HOURS}h, dir=${RECORDINGS_DIR}"

if [ ! -d "$RECORDINGS_DIR" ]; then
    echo "==> Recordings directory not found, skipping"
    exit 0
fi

# Count segments before cleanup
BEFORE=$(find "$RECORDINGS_DIR" -name "*.ts" | wc -l)

# Delete .ts files older than DVR_RETENTION_HOURS
find "$RECORDINGS_DIR" \
    -name "*.ts" \
    -mmin "+$((DVR_RETENTION_HOURS * 60))" \
    -delete

# Remove empty stream directories
find "$RECORDINGS_DIR" -type d -empty -delete 2>/dev/null || true

# Count segments after cleanup
AFTER=$(find "$RECORDINGS_DIR" -name "*.ts" | wc -l)
DELETED=$((BEFORE - AFTER))

echo "==> Deleted ${DELETED} segments (${BEFORE} → ${AFTER} remaining)"
df -h "$NVME_MOUNT_PATH"
