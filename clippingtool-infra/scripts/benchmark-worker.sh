#!/usr/bin/env bash
# =============================================================================
# Benchmark FFmpeg worker capacity.
# Run this on a freshly provisioned worker server before setting MAX_CONCURRENCY.
#
# Tests the actual FFmpeg throughput for your pipeline so you can set
# CONCURRENCY_CLIP_COPY and CONCURRENCY_TRANSCODE to realistic values.
#
# Usage:
#   ./scripts/benchmark-worker.sh [job_type] [concurrent_jobs] [duration_secs]
#
# Examples:
#   ./scripts/benchmark-worker.sh copy 4 60       # test 4 concurrent stream-copy jobs
#   ./scripts/benchmark-worker.sh transcode 2 120 # test 2 concurrent 1080p transcodes
#   ./scripts/benchmark-worker.sh transcode 1 60  # baseline: how long does 1 job take?
#
# What to look for:
#   - CPU stays below 70% sustained
#   - /tmp disk does not fill up
#   - Jobs complete in reasonable wall-clock time
#
# Prerequisites:
#   - FFmpeg installed (apt install ffmpeg)
#   - A short .ts test segment to process (generate one below or copy from media node)
# =============================================================================

set -euo pipefail

JOB_TYPE="${1:-transcode}"
CONCURRENCY="${2:-2}"
DURATION="${3:-60}"
WORK_DIR="${WORK_DIR:-/tmp/clippingtool-bench}"

echo "==> FFmpeg worker benchmark"
echo "    Job type:    ${JOB_TYPE}"
echo "    Concurrency: ${CONCURRENCY} simultaneous jobs"
echo "    Duration:    ${DURATION}s"
echo ""

# Verify FFmpeg is available
if ! command -v ffmpeg &>/dev/null; then
    echo "ERROR: ffmpeg not found. Install with: apt install ffmpeg libavcodec-extra"
    exit 1
fi

echo "--- FFmpeg version"
ffmpeg -version 2>&1 | head -1

echo ""
echo "--- Generating test source (1080p 10-second synthetic clip)"
mkdir -p "${WORK_DIR}"
SOURCE="${WORK_DIR}/source.ts"

if [ ! -f "${SOURCE}" ]; then
    ffmpeg -y -f lavfi \
        -i "testsrc2=size=1920x1080:rate=30" \
        -f lavfi \
        -i "sine=frequency=440:sample_rate=48000" \
        -t 10 \
        -c:v libx264 -preset veryfast -b:v 6M \
        -c:a aac -b:a 128k \
        -f mpegts "${SOURCE}" \
        -loglevel error
    echo "    Source generated: ${SOURCE} ($(du -sh "${SOURCE}" | cut -f1))"
else
    echo "    Using existing source: ${SOURCE}"
fi

echo ""
echo "--- Starting ${CONCURRENCY} concurrent ${JOB_TYPE} jobs"
echo "    Monitoring for ${DURATION}s..."
echo ""

PIDS=()
START_TIME=$(date +%s)

for i in $(seq 1 "${CONCURRENCY}"); do
    JOB_DIR="${WORK_DIR}/job-bench-${i}"
    mkdir -p "${JOB_DIR}"
    OUTPUT="${JOB_DIR}/output.mp4"

    case "${JOB_TYPE}" in
        copy)
            # Stream copy — fast, I/O bound
            ffmpeg -y -i "${SOURCE}" \
                -c copy \
                -movflags +faststart \
                "${OUTPUT}" -loglevel error &
            PIDS+=($!)
            ;;
        transcode)
            # Full 1080p → vertical (9:16) transcode with overlay — CPU bound
            ffmpeg -y -i "${SOURCE}" \
                -vf "crop=607:1080:657:0,scale=1080:1920,drawtext=text='ClippingTool':fontsize=40:fontcolor=white:x=50:y=50" \
                -c:v libx264 -preset veryfast -crf 23 \
                -c:a aac -b:a 128k \
                -movflags +faststart \
                "${OUTPUT}" -loglevel error &
            PIDS+=($!)
            ;;
        thumbnail)
            # Single frame extraction — very fast
            ffmpeg -y -i "${SOURCE}" \
                -vf "select=eq(n\,0),scale=1280:720" \
                -frames:v 1 \
                "${JOB_DIR}/thumb.jpg" -loglevel error &
            PIDS+=($!)
            ;;
        *)
            echo "ERROR: Unknown job type '${JOB_TYPE}'. Use: copy | transcode | thumbnail"
            exit 1
            ;;
    esac
done

echo "    ${#PIDS[@]} jobs started (PIDs: ${PIDS[*]})"
echo ""

# Monitor for the benchmark duration
for t in $(seq 5 5 "${DURATION}"); do
    sleep 5

    ELAPSED=$(($(date +%s) - START_TIME))

    # Count still-running jobs
    RUNNING=0
    for PID in "${PIDS[@]}"; do
        kill -0 "${PID}" 2>/dev/null && RUNNING=$((RUNNING + 1)) || true
    done

    # CPU usage
    CPU=$(top -bn1 2>/dev/null | grep "Cpu(s)" | awk '{print $2}' | cut -d'%' -f1 || echo "?")

    # Memory
    MEM=$(free -m 2>/dev/null | grep Mem | awk '{printf "%.0f%%", $3/$2*100}' || echo "?")

    # Disk usage of work dir
    DISK=$(df -h "${WORK_DIR}" 2>/dev/null | tail -1 | awk '{print $5}' || echo "?")

    echo "    t=${ELAPSED}s  running=${RUNNING}/${CONCURRENCY}  CPU=${CPU}  MEM=${MEM}  /tmp=${DISK}"

    # If all jobs finished early, we're done
    if [ "${RUNNING}" -eq 0 ]; then
        WALL=$(($(date +%s) - START_TIME))
        echo ""
        echo "    All jobs completed in ${WALL}s"
        break
    fi
done

# Wait for any remaining jobs
for PID in "${PIDS[@]}"; do
    wait "${PID}" 2>/dev/null || true
done

TOTAL_WALL=$(($(date +%s) - START_TIME))

echo ""
echo "==> Benchmark results"
echo "    Job type:         ${JOB_TYPE}"
echo "    Concurrency:      ${CONCURRENCY}"
echo "    Total wall time:  ${TOTAL_WALL}s"
echo "    Time per job:     ~$((TOTAL_WALL / CONCURRENCY))s average"
echo ""

# Check outputs
SUCCESSFUL=0
for i in $(seq 1 "${CONCURRENCY}"); do
    case "${JOB_TYPE}" in
        thumbnail)
            [ -f "${WORK_DIR}/job-bench-${i}/thumb.jpg" ] && SUCCESSFUL=$((SUCCESSFUL+1)) || true
            ;;
        *)
            [ -f "${WORK_DIR}/job-bench-${i}/output.mp4" ] && SUCCESSFUL=$((SUCCESSFUL+1)) || true
            ;;
    esac
done

echo "    Successful jobs:  ${SUCCESSFUL}/${CONCURRENCY}"
echo ""
echo "==> Guidance"
if [ "${JOB_TYPE}" = "transcode" ]; then
    echo "    For 1080p → vertical transcode (crop + scale + overlay):"
    echo "    - If ${CONCURRENCY} jobs used < 70% CPU: your MAX_CONCURRENCY can be higher"
    echo "    - If CPU peaked > 80%: reduce CONCURRENCY_TRANSCODE"
    echo "    - Rule of thumb: CONCURRENCY_TRANSCODE ≈ vCPU / 4 with 'veryfast' preset"
elif [ "${JOB_TYPE}" = "copy" ]; then
    echo "    For stream-copy (no encode):"
    echo "    - Copy jobs are I/O bound — CPU headroom doesn't matter much"
    echo "    - Watch /tmp disk fill rate and R2 upload bandwidth"
    echo "    - CONCURRENCY_CLIP_COPY can usually be much higher than vCPU count"
fi

echo ""
echo "    Cleaning up benchmark files..."
rm -rf "${WORK_DIR}"/job-bench-*
echo "    Done."
