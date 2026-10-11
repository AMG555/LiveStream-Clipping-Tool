
# MediaMTX Deployment Guide

This document covers everything needed to deploy, configure, and operate MediaMTX
on a ClippingTool media node. Start here after `nvme-setup.sh` is complete and the
`.env` file is populated.

---

## 1. Install MediaMTX

MediaMTX ships as a single static binary — no runtime dependencies.

```bash
# Set the version (check https://github.com/bluenviron/mediamtx/releases for latest)
MEDIAMTX_VERSION="v1.9.0"
ARCH=$(uname -m | sed 's/x86_64/amd64/;s/aarch64/arm64/')

# Download and extract
wget -q "https://github.com/bluenviron/mediamtx/releases/download/${MEDIAMTX_VERSION}/mediamtx_${MEDIAMTX_VERSION}_linux_${ARCH}.tar.gz" \
  -O /tmp/mediamtx.tar.gz
mkdir -p /opt/mediamtx
tar -xzf /tmp/mediamtx.tar.gz -C /opt/mediamtx
rm /tmp/mediamtx.tar.gz

# Verify
/opt/mediamtx/mediamtx --version
```

---

## 2. Apply configuration

```bash
# Source your .env to get the variable values
set -a; source /opt/clippingtool/media-node/.env; set +a

# Substitute variables from the template
envsubst < /opt/clippingtool/media-node/config/mediamtx.yml.template \
  > /opt/mediamtx/mediamtx.yml

# Verify the output looks correct
cat /opt/mediamtx/mediamtx.yml
```

**Verify critical settings before starting:**

```bash
grep -E "apiAddress|authHTTPAddress|recordPath" /opt/mediamtx/mediamtx.yml
```

Expected:
```
apiAddress: 127.0.0.1:9997         ← must be 127.0.0.1, never 0.0.0.0
authHTTPAddress: https://api.clippingtool.com/v1/internal/mediamtx/auth
recordPath: /data/recordings/%path/%Y-%m-%dT%H-%M-%S.ts
```

---

## 3. Start MediaMTX

```bash
# Enable and start systemd units
sudo systemctl enable mediamtx
sudo systemctl start mediamtx

# Verify it started
sudo systemctl status mediamtx
sudo journalctl -u mediamtx -f

# Test the API is responding (local only)
curl http://127.0.0.1:9997/v3/paths/list
```

---

## 4. Stream path naming convention

Every stream path in ClippingTool follows this pattern:

```
live/{organization_id}/{stream_id}
```

Examples:
```
live/org-abc12345/stream-xyz67890
live/org-def11111/stream-qrs22222
```

The Rust control plane creates paths dynamically via the MediaMTX HTTP API when a stream
is assigned to this node. You never manually add paths to `mediamtx.yml`.

**RTMP ingest URL for broadcasters:**
```
rtmp://<node-ip>:1935/live/<organization_id>/<stream_id>
```

**Stream key:** the `stream_credentials.stream_key` value from the database. MediaMTX
validates it by calling the control plane auth endpoint.

**HLS playback URL:**
```
http://<node-ip>:8888/live/<organization_id>/<stream_id>/index.m3u8
```

---

## 5. Dynamic path management via MediaMTX API

The Rust control plane manages paths via the MediaMTX HTTP API. These calls happen
automatically — you don't need to run them manually. They are documented here for
operational understanding.

### Add a path (when a stream is assigned to this node)

```bash
curl -X POST http://127.0.0.1:9997/v3/config/paths/add/live/org-abc/stream-xyz \
  -H "Content-Type: application/json" \
  -d '{
    "record": true,
    "source": "publisher",
    "sourceOnDemand": false
  }'
```

### Remove a path (when a stream is deleted)

```bash
curl -X DELETE http://127.0.0.1:9997/v3/config/paths/delete/live/org-abc/stream-xyz
```

### List active paths

```bash
curl http://127.0.0.1:9997/v3/paths/list | jq '.items[] | {name, readyTime}'
```

---

## 6. RTMP forwarding to YouTube / Facebook

When a publisher activates forwarding to a destination, the Rust control plane patches
the path config to add a `runOnPublish` command:

```bash
# Pattern sent by the control plane:
curl -X PATCH http://127.0.0.1:9997/v3/config/paths/patch/live/org-abc/stream-xyz \
  -H "Content-Type: application/json" \
  -d '{
    "runOnPublish": "ffmpeg -re -i rtsp://localhost:8554/live/org-abc/stream-xyz -c copy -f flv rtmp://a.rtmp.youtube.com/live2/YOUR_STREAM_KEY",
    "runOnPublishRestart": true
  }'
```

**Multiple destinations** use ffmpeg's tee muxer:

```bash
"runOnPublish": "ffmpeg -re -i rtsp://localhost:8554/live/org-abc/stream-xyz -c copy -f tee \"[f=flv]rtmp://a.rtmp.youtube.com/live2/KEY|[f=flv]rtmps://live-api-s.facebook.com:443/rtmp/KEY\""
```

To stop forwarding (publisher deactivates destination):
```bash
curl -X PATCH http://127.0.0.1:9997/v3/config/paths/patch/live/org-abc/stream-xyz \
  -H "Content-Type: application/json" \
  -d '{"runOnPublish": "", "runOnPublishRestart": false}'
```

---

## 7. DVR recording structure

MediaMTX writes 1-minute `.ts` segments:

```
/data/recordings/
  live/
    org-abc12345/
      stream-xyz67890/
        2025-01-15T11-15-00.ts
        2025-01-15T11-16-00.ts
        2025-01-15T11-17-00.ts
        ...
```

The segment index in PostgreSQL (`recording_segments` table) is populated by the Rust
control plane when it receives `stream-started` and `stream-stopped` webhook callbacks.

The cleanup timer (`clippingtool-cleanup.timer`) runs every 15 minutes and deletes
segments older than `DVR_RETENTION_HOURS`.

---

## 8. Upgrade procedure

To upgrade MediaMTX to a new version **without disrupting live streams**:

```bash
# 1. Set node to DRAINING via control plane (no new streams assigned)
curl -X PATCH \
  -H "Authorization: Bearer $NODE_API_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"state": "DRAINING"}' \
  "$CONTROL_PLANE_URL/v1/internal/media-nodes/$NODE_ID"

# 2. Wait until active_streams = 0
watch -n 30 "curl -s http://127.0.0.1:9997/v3/paths/list | jq '[.items[] | select(.readyTime != null)] | length'"

# 3. Stop MediaMTX
sudo systemctl stop mediamtx

# 4. Download and replace the binary
MEDIAMTX_VERSION="v1.10.0"  # new version
ARCH=$(uname -m | sed 's/x86_64/amd64/;s/aarch64/arm64/')
wget -q "https://github.com/bluenviron/mediamtx/releases/download/${MEDIAMTX_VERSION}/mediamtx_${MEDIAMTX_VERSION}_linux_${ARCH}.tar.gz" -O /tmp/mediamtx.tar.gz
tar -xzf /tmp/mediamtx.tar.gz -C /opt/mediamtx mediamtx
/opt/mediamtx/mediamtx --version  # verify

# 5. Re-apply config (in case the new version has new config keys)
set -a; source /opt/clippingtool/media-node/.env; set +a
envsubst < /opt/clippingtool/media-node/config/mediamtx.yml.template > /opt/mediamtx/mediamtx.yml

# 6. Start MediaMTX
sudo systemctl start mediamtx
sudo systemctl status mediamtx

# 7. Set node back to ACTIVE
curl -X PATCH \
  -H "Authorization: Bearer $NODE_API_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"state": "ACTIVE"}' \
  "$CONTROL_PLANE_URL/v1/internal/media-nodes/$NODE_ID"
```

---

## 9. Troubleshooting

### RTMP publish fails (stream key rejected)

The control plane auth endpoint returned non-200. Check:
```bash
# What does the auth endpoint say for this stream key?
curl -X POST \
  -H "Content-Type: application/json" \
  -d '{"action":"publish","path":"live/org-abc/stream-xyz","protocol":"rtmp","query":"","user":"","password":"YOUR_STREAM_KEY"}' \
  "$CONTROL_PLANE_URL/v1/internal/mediamtx/auth"
```

Check the control plane logs for the auth decision.

### HLS playback shows no segments

```bash
# Is MediaMTX receiving the RTMP stream?
curl http://127.0.0.1:9997/v3/paths/list | jq '.items[] | select(.readyTime != null)'

# Are segments being written to NVMe?
ls -lh /data/recordings/live/org-abc/stream-xyz/

# Is NVMe mounted and writable?
df -h /data
touch /data/test && rm /data/test && echo "writable"
```

### High NVMe disk usage

```bash
df -h /data
du -sh /data/recordings/*/   # space per stream

# Force a cleanup run
/opt/clippingtool/media-node/scripts/cleanup-segments.sh
```

### RTMP forwarding to YouTube fails

```bash
# Check the runOnPublish process for the path
curl http://127.0.0.1:9997/v3/paths/get/live/org-abc/stream-xyz | jq '.runOnPublish'

# Check for FFmpeg in the process list
ps aux | grep ffmpeg

# Watch FFmpeg stderr (if available via journalctl)
sudo journalctl -u mediamtx --since "5 minutes ago" | grep -i ffmpeg
```

---

## See also

- [CAPACITY-PLANNING.md](CAPACITY-PLANNING.md)
- [Add media node runbook](../../clippingtool-docs/runbooks/RUNBOOK-add-media-node.md)
- [Drain media node runbook](../../clippingtool-docs/runbooks/RUNBOOK-drain-media-node.md)
- [MediaMTX API reference](https://bluenviron.github.io/mediamtx/)
