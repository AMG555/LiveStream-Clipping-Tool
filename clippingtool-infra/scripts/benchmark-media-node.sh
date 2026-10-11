#!/usr/bin/env bash
# Benchmark script to establish actual safe channel capacity for a MediaMTX node.
# Run this on a freshly provisioned media node with no live traffic.
#
# Usage: ./scripts/benchmark-media-node.sh [stream_count] [duration_secs]
# Example: ./scripts/benchmark-media-node.sh 25 120

set -euo pipefail

STREAM_COUNT="${1:-20}"
DURATION="${2:-120}"
MEDIAMTX_HOST="${MEDIAMTX_HOST:-localhost}"
RTMP_PORT="${MEDIAMTX_RTMP_PORT:-1935}"

echo "==> Starting benchmark: ${STREAM_COUNT} streams for ${DURATION}s"
echo "==> Target: ${MEDIAMTX_HOST}:${RTMP_PORT}"

# Verify FFmpeg is available
if ! command -v ffmpeg &>/dev/null; then
    echo "ERROR: ffmpeg not found. Install it first."
    exit 1
fi

# Start test streams
PIDS=()
for i in $(seq 1 "$STREAM_COUNT"); do
    ffmpeg -re \
        -f lavfi -i "testsrc2=size=1920x1080:rate=30" \
        -f lavfi -i "sine=frequency=440:sample_rate=48000" \
        -c:v libx264 -b:v 5M -preset veryfast -tune zerolatency \
        -c:a aac -b:a 128k \
        -f flv "rtmp://${MEDIAMTX_HOST}:${RTMP_PORT}/live/bench-stream-${i}" \
        -loglevel error &
    PIDS+=($!)
done

echo "==> ${STREAM_COUNT} test streams started. Monitoring for ${DURATION}s..."
echo ""

# Monitor for the benchmark duration
for t in $(seq 10 10 "$DURATION"); do
    sleep 10
    echo "--- t=${t}s"
    
    # CPU usage
    CPU=$(top -bn1 | grep "Cpu(s)" | awk '{print $2}' | cut -d'%' -f1)
    echo "    CPU usage: ${CPU}%"
    
    # Memory usage
    MEM=$(free | grep Mem | awk '{printf "%.1f", $3/$2 * 100}')
    echo "    Memory usage: ${MEM}%"
    
    # Network
    if command -v ifstat &>/dev/null; then
        ifstat -i eth0 1 1 | tail -1
    fi
    
    # Active streams via MediaMTX API
    ACTIVE=$(curl -s "http://localhost:9997/v3/paths/list" 2>/dev/null | jq '.items | length' 2>/dev/null || echo "API unavailable")
    echo "    Active MediaMTX streams: ${ACTIVE}"
    
    # NVMe I/O if available
    if [ -b /dev/nvme0n1 ]; then
        iostat -x /dev/nvme0n1 1 1 2>/dev/null | tail -2 | head -1 | awk '{print "    NVMe write (MB/s):", $8}' || true
    fi
    echo ""
done

# Stop all test streams
echo "==> Stopping test streams..."
for PID in "${PIDS[@]}"; do
    kill "$PID" 2>/dev/null || true
done
wait "${PIDS[@]}" 2>/dev/null || true

echo "==> Benchmark complete."
echo ""
echo "Review the metrics above to establish your safe capacity limit."
echo "Set capacity_limit to 70% of the stream count where metrics stayed healthy."
echo "See: docs/CAPACITY-PLANNING.md"
