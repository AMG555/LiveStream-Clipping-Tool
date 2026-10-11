# Capacity Planning — MediaMTX nodes

This document guides establishing the actual safe channel capacity for your specific
hardware configuration. **Never rely on the ~20 channel conservative default without
benchmarking your actual workload.**

---

## Variables that affect capacity

Each of these multiplies or divides your actual capacity:

| Variable | Lower capacity | Higher capacity |
|---|---|---|
| Bitrate per stream | 8 Mbps | 2 Mbps |
| Resolution | 1080p60 | 720p30 |
| DVR recording enabled | Yes (NVMe writes) | No |
| RTMP forwarding to YouTube | Yes (+re-read NVMe) | No |
| Number of HLS viewers | Many | Zero |
| NVMe type | SATA SSD | NVMe (PCIe 4.0) |
| Network | 1 Gbps | 10 Gbps |

---

## Benchmark procedure

### Step 1 — Baseline NVMe write throughput

```bash
# Test sequential write speed (simulates recording)
fio --name=write_test \
    --directory=/data/tmp \
    --ioengine=libaio \
    --direct=1 \
    --rw=write \
    --bs=256k \
    --numjobs=8 \
    --runtime=60 \
    --time_based \
    --group_reporting

# Target: >1 GB/s sequential write for 20 concurrent 8 Mbps streams
```

### Step 2 — Simulate concurrent RTMP ingest

Use FFmpeg to generate test streams:

```bash
# Generate N test RTMP streams from this server or another machine
for i in $(seq 1 20); do
    ffmpeg -re \
        -f lavfi -i testsrc2=size=1920x1080:rate=30 \
        -f lavfi -i sine=frequency=440:sample_rate=48000 \
        -c:v libx264 -b:v 5M -preset veryfast \
        -c:a aac -b:a 128k \
        -f flv "rtmp://localhost:1935/live/test-stream-$i" &
done

wait
```

### Step 3 — Monitor during load test

```bash
# CPU and memory
htop

# Network bandwidth
iftop -i eth0

# NVMe write rate
iostat -x 1 /dev/nvme0n1

# Active MediaMTX streams
curl -s http://localhost:9997/v3/paths/list | jq '.items | length'

# MediaMTX metrics
curl -s http://localhost:9998/metrics | grep clippingtool
```

### Step 4 — Establish safe capacity limit

Run the load test at increasing stream counts. Identify the point where any of these
occurs:

- CPU > 80% sustained
- Network > 800 Mbps (80% of 1 Gbps)
- NVMe write rate causing latency (iostat `await` > 5ms)
- MediaMTX memory > 80% of installed RAM

The stream count at that point is your **tested capacity**. Set `capacity_limit` in the
control plane to **70% of tested capacity**.

---

## Reference sizing

### Conservative (safe starting point)

| Hardware | Concurrent streams |
|---|---|
| 8 cores, 32 GB RAM, 2 TB NVMe, 1 Gbps | ~20 |

### Higher capacity (benchmark-validated)

| Hardware | Concurrent streams |
|---|---|
| 16 cores, 64 GB RAM, 4 TB NVMe, 10 Gbps | Benchmark required |

---

## Scaling decision rule

When the lightest-loaded node reaches 60% of its `capacity_limit`:
- Provision a new node (see [RUNBOOK-add-media-node.md](../../clippingtool-docs/runbooks/RUNBOOK-add-media-node.md))
- The scheduler will start using the new node for new streams automatically
