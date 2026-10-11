#!/usr/bin/env bash
# Install FFmpeg with required codec support on Debian/Ubuntu.
# Run as root (or with sudo) on a fresh server.

set -euo pipefail

echo "==> Installing FFmpeg with codec support"

# Method 1: APT (Debian/Ubuntu — includes most codecs)
apt-get update
apt-get install -y --no-install-recommends \
    ffmpeg \
    libavcodec-extra  # Extra codecs (H.264, AAC, etc.)

# Verify installation
ffmpeg -version
echo "FFmpeg codec list (key codecs):"
ffmpeg -codecs 2>/dev/null | grep -E "H.264|H.265|AAC|VP9|AV1" || true

echo "==> FFmpeg installation complete"
echo "Binary location: $(which ffmpeg)"
