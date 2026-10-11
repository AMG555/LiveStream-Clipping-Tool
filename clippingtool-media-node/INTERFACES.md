# Interfaces — clippingtool-media-node

---

## Exposes (inbound to this node)

| Port | Protocol | Visibility | Purpose |
|---|---|---|---|
| `1935` | TCP | Public | RTMP ingest from encoders (OBS, hardware) |
| `8888` | TCP | Public | HLS playback (viewer browsers) |
| `9997` | TCP | **Internal only** | MediaMTX HTTP API (control plane access via internal network) |
| `9998` | TCP | **Internal only** | Prometheus `/metrics` scraping |

Port `9997` is bound to `127.0.0.1` in the MediaMTX config. Access from the control plane
is via the internal/private network interface, not the public interface.

---

## Calls out to (outbound from this node)

### Control plane API (via Rust agent)

- `POST {CONTROL_PLANE_URL}/v1/internal/media-nodes/{NODE_ID}/register` — on startup
- `POST {CONTROL_PLANE_URL}/v1/internal/media-nodes/{NODE_ID}/heartbeat` — every 30s
- `PATCH {CONTROL_PLANE_URL}/v1/internal/media-nodes/{NODE_ID}` — state transitions

### MediaMTX webhooks (called by MediaMTX to the agent → agent calls control plane)

- `POST {CONTROL_PLANE_URL}/v1/internal/media-nodes/{NODE_ID}/stream-started` — on RTMP publish
- `POST {CONTROL_PLANE_URL}/v1/internal/media-nodes/{NODE_ID}/stream-stopped` — on RTMP unpublish

### Control plane auth endpoint (called by MediaMTX on RTMP publish)

- `POST {CONTROL_PLANE_URL}/v1/internal/mediamtx/auth` — stream key validation

### Cloudflare R2 (segment archival)

- Via `rclone` or `sync-to-r2.sh`
- Writes to: `r2://{R2_BUCKET_NAME}/recordings/`

---

## Writes to NVMe

```
{NVME_MOUNT_PATH}/recordings/
  {stream-path}/
    2025-01-15T11-15-00.ts   — 1-minute segments (mediatype: MPEG-TS)
    2025-01-15T11-16-00.ts
    ...
```

Segment naming: `{YYYY}-{MM}-{DD}T{HH}-{MM}-{SS}.ts` (UTC)

Segments are kept locally for `DVR_RETENTION_HOURS` (default 12 hours) then archived to Cloudflare R2
(providing up to 48 hours total DVR clipping window) and purged from local NVMe.

---

## Heartbeat payload (sent to control plane every 30s)

```json
{
  "cpu_pct": 34.2,
  "memory_pct": 58.1,
  "disk_usage_pct": 42.7,
  "active_streams": 12,
  "aggregate_bitrate_kbps": 72000,
  "state": "ACTIVE"
}
```

---

## Node lifecycle states

| State | New streams assigned | Description |
|---|---|---|
| `ACTIVE` | Yes | Normal operation |
| `DRAINING` | No | Pre-maintenance; existing streams continue |
| `MAINTENANCE` | No | Undergoing maintenance |
| `OFFLINE` | No | Not running |
