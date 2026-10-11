#!/usr/bin/env bash
# Sync recording segments to Cloudflare R2 for archival.
# Run after a stream ends, or on a schedule for long-running streams.
#
# Uses rclone with an S3-compatible R2 remote named "r2".
# Configure rclone first: rclone config → add S3 remote → set endpoint to R2 URL.
#
# Environment variables (from .env):
#   NVME_MOUNT_PATH       — Source directory (default: /data)
#   R2_BUCKET_NAME        — R2 bucket name
#   DVR_RETENTION_HOURS   — Only archive segments older than this (don't archive hot segments)

set -euo pipefail

NVME_MOUNT_PATH="${NVME_MOUNT_PATH:-/data}"
R2_BUCKET_NAME="${R2_BUCKET_NAME:?R2_BUCKET_NAME is required}"
RECORDINGS_DIR="${NVME_MOUNT_PATH}/recordings"

# Only sync segments older than 1 hour (avoid syncing actively-written segments)
ARCHIVE_OLDER_THAN_MINS="${ARCHIVE_OLDER_THAN_MINS:-60}"

echo "==> sync-to-r2: bucket=${R2_BUCKET_NAME}, source=${RECORDINGS_DIR}"

if [ ! -d "$RECORDINGS_DIR" ]; then
    echo "==> No recordings directory, skipping"
    exit 0
fi

# Find segments ready for archival
SEGMENTS_TO_SYNC=$(find "$RECORDINGS_DIR" \
    -name "*.ts" \
    -mmin "+${ARCHIVE_OLDER_THAN_MINS}" \
    | head -1000)  # Process max 1000 segments per run

if [ -z "$SEGMENTS_TO_SYNC" ]; then
    echo "==> No segments to archive"
    exit 0
fi

COUNT=$(echo "$SEGMENTS_TO_SYNC" | wc -l)
echo "==> Syncing ${COUNT} segments to R2"

# Use rclone sync (idempotent)
# rclone must be configured with an "r2" remote pointing to your R2 bucket
rclone copy \
    --include "*.ts" \
    --min-age "${ARCHIVE_OLDER_THAN_MINS}m" \
    --transfers 8 \
    --checkers 16 \
    --log-level INFO \
    "$RECORDINGS_DIR" \
    "r2:${R2_BUCKET_NAME}/recordings/"

echo "==> Sync complete"
