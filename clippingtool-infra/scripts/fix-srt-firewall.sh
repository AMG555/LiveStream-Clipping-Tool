#!/usr/bin/env bash
# =============================================================================
# fix-srt-firewall.sh — Open SRT port 8890/udp on existing media nodes
#
# PURPOSE
#   Existing media nodes provisioned before this fix do not have
#   ufw allow 8890/udp. SRT ingest broadcasts are silently dropped by
#   the firewall. This script applies the single missing rule idempotently
#   and verifies it is active.
#
# USAGE
#   # Single node:
#   ./scripts/fix-srt-firewall.sh 139.84.134.22
#
#   # Multiple nodes (space-separated):
#   ./scripts/fix-srt-firewall.sh 139.84.134.22 45.77.110.88 95.179.200.4
#
#   # From a file (one IP per line):
#   xargs ./scripts/fix-srt-firewall.sh < media-node-ips.txt
#
# PREREQUISITES
#   SSH key-based access to root@<ip> (same key used for provisioning)
#
# IDEMPOTENT
#   Safe to run multiple times. ufw does not add a duplicate rule if the
#   rule already exists — it prints "Skipping adding existing rule".
#
# VERIFICATION
#   After each node the script confirms ufw status shows 8890/udp ALLOW.
#   Exit code is non-zero if any node fails.
# =============================================================================

set -euo pipefail

if [[ $# -eq 0 ]]; then
    echo "Usage: $0 <ip> [ip2 ip3 ...]" >&2
    echo "       $0 139.84.134.22 45.77.110.88" >&2
    exit 1
fi

FAILED=0

for IP in "$@"; do
    echo ""
    echo "==> [$IP] Applying SRT firewall fix..."

    ssh -o StrictHostKeyChecking=no \
        -o ConnectTimeout=10 \
        -o BatchMode=yes \
        "root@${IP}" bash << 'REMOTE'
set -euo pipefail

# Add the rule — ufw silently skips if it already exists
ufw allow 8890/udp comment 'SRT ingest (MediaMTX)'

# Reload ufw to make the new rule immediately active
ufw reload

# Verify the rule is now present
echo "--- UFW status (8890/udp):"
if ufw status | grep -q '8890/udp'; then
    echo "    OK: 8890/udp is OPEN"
else
    echo "    ERROR: 8890/udp NOT found in ufw status after reload" >&2
    exit 1
fi

# Show the full line for confirmation
ufw status | grep 8890
REMOTE

    # shellcheck disable=SC2181
    if [[ $? -ne 0 ]]; then
        echo "    FAILED on ${IP}" >&2
        FAILED=$((FAILED + 1))
    else
        echo "    SUCCESS: ${IP} SRT port open"
    fi
done

echo ""
if [[ $FAILED -gt 0 ]]; then
    echo "ERROR: $FAILED node(s) failed. Re-run this script for the failed IPs." >&2
    exit 1
fi

echo "==> All nodes fixed. SRT ingest is now reachable on port 8890/udp."
echo ""
echo "Next steps:"
echo "  1. Test SRT ingest from a broadcaster:"
echo "     ffmpeg -re -i test.mp4 -c copy -f mpegts 'srt://<node-ip>:8890?streamid=live/test-key'"
echo "  2. Confirm the stream appears in MediaMTX:"
echo "     ssh root@<node-ip> 'curl -s http://127.0.0.1:9997/v3/paths/list | jq .'"
