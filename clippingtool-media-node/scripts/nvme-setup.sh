#!/usr/bin/env bash
# Setup and mount the NVMe drive for recording storage.
# Run as root on initial server provisioning.

set -euo pipefail

MOUNT_PATH="${NVME_MOUNT_PATH:-/data}"
NVME_DEVICE="${1:-/dev/nvme0n1}"

echo "==> NVMe setup: device=${NVME_DEVICE}, mount=${MOUNT_PATH}"

# Verify the device exists
if [ ! -b "$NVME_DEVICE" ]; then
    echo "ERROR: ${NVME_DEVICE} is not a block device"
    echo "Available block devices:"
    lsblk
    exit 1
fi

# Check if already mounted
if mountpoint -q "$MOUNT_PATH"; then
    echo "==> ${MOUNT_PATH} is already mounted. Skipping."
    exit 0
fi

echo "==> WARNING: This will format ${NVME_DEVICE}. Ctrl+C within 10 seconds to cancel."
sleep 10

# Create GPT partition table and single partition
parted -s "$NVME_DEVICE" mklabel gpt
parted -s "$NVME_DEVICE" mkpart primary ext4 0% 100%

# Format with ext4
mkfs.ext4 -L recordings "${NVME_DEVICE}p1"

# Create mount point
mkdir -p "$MOUNT_PATH"

# Get UUID for fstab entry
UUID=$(blkid -s UUID -o value "${NVME_DEVICE}p1")
echo "==> UUID: ${UUID}"

# Add to /etc/fstab (idempotent)
if ! grep -q "$UUID" /etc/fstab; then
    echo "UUID=${UUID}  ${MOUNT_PATH}  ext4  defaults,noatime  0  2" >> /etc/fstab
    echo "==> Added to /etc/fstab"
fi

# Mount
mount "$MOUNT_PATH"
echo "==> Mounted ${NVME_DEVICE}p1 at ${MOUNT_PATH}"

# Create recording directory structure
mkdir -p "${MOUNT_PATH}/recordings"
mkdir -p "${MOUNT_PATH}/tmp"

# Set ownership
chown -R mediamtx:mediamtx "${MOUNT_PATH}/recordings"
chown -R clippingtool:clippingtool "${MOUNT_PATH}/tmp"

echo "==> NVMe setup complete"
df -h "$MOUNT_PATH"
