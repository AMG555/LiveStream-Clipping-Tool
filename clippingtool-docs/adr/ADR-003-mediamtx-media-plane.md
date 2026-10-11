# ADR-003: MediaMTX for the live media plane

**Date:** 2025-01-15
**Status:** Accepted

---

## Context

The platform requires a live media server that can:

- Accept RTMP ingest from broadcasters (OBS, hardware encoders)
- Serve HLS to viewers (browser playback)
- Re-stream (forward) to YouTube, Facebook, and custom RTMP destinations simultaneously
- Record incoming streams as `.ts` segments to local NVMe for DVR
- Expose an HTTP API for programmatic control (start/stop forwarding, query active paths)
- Run on bare-metal Linux servers alongside local NVMe storage
- Scale horizontally as a pool of independent nodes (not a clustered system)
- Be open source or permissively licensed (no per-stream licensing cost)

---

## Decision

Use **MediaMTX** (formerly rtsp-simple-server) as the live media server on each media node.

MediaMTX is a single static binary, zero-dependency media server written in Go that supports:
- RTMP/RTMPS ingest and output
- HLS (and LHLS) output
- SRT ingest
- Recording to local files (`.ts` segments) with configurable path templates
- HTTP API on port 9997 for programmatic control
- On-demand path creation (streams created dynamically when a client connects)
- Webhook callbacks to the control plane when streams start/stop

---

## Consequences

**What becomes easier:**
- Deploying a media node is installing one binary + a config file
- The HTTP API (port 9997) allows the Rust control plane to manage streams without restarting MediaMTX
- Webhook callbacks on `onPublish` / `onUnpublish` events feed real-time stream state into the control plane
- Horizontal scaling: each node is independent, no cluster state to manage
- Zero per-stream licensing cost (BSD 2-Clause license)
- RTMP forwarding (push) to YouTube/Facebook is a native MediaMTX feature

**What becomes harder:**
- Advanced analytics (need to parse MediaMTX metrics or implement our own)
- Cluster-level failover (each node is independent; backup-input HA is a future feature)
- HLS latency optimization below ~3 seconds requires LHLS or LL-HLS configuration tuning

**Operational requirements:**
- MediaMTX config is templated and managed by `clippingtool-media-node`
- Path configuration (stream routing) is managed via the HTTP API from the Rust control plane
- The Rust agent on each node sends heartbeats and metrics to the control plane

---

## Alternatives considered

### Nginx + nginx-rtmp-module

**Pros:** Widely deployed, large community, doubles as an HTTP server

**Cons:**
- No native HTTP API for programmatic control (requires custom Lua or a separate API layer)
- No built-in HLS DVR segment management
- Configuration is static (requires Nginx reload to add/remove streams)
- Less actively maintained for media use cases than MediaMTX

**Rejected because:** Lack of a programmatic API makes dynamic stream management significantly harder.

### Wowza Streaming Engine

**Pros:** Enterprise support, advanced analytics, mature feature set

**Cons:**
- Per-stream or per-connection licensing cost at scale
- Java-based: higher memory footprint than a Go binary
- Proprietary: no ability to modify behavior for edge cases
- Harder to deploy in a simple systemd-managed bare-metal setup

**Rejected because:** Licensing cost and proprietary nature are incompatible with the cost model.

### SRS (Simple Realtime Server)

**Pros:** High performance, good HLS support, active development, HTTP API

**Cons:**
- HTTP API is less comprehensive than MediaMTX's for path management
- RTMP forwarding requires more configuration than MediaMTX's `runOnPublish` / forwarding hooks
- C++ codebase requires more expertise to debug or patch

**Rejected because:** MediaMTX's API coverage and zero-dependency single binary are a better fit
for the declarative, API-driven management model the control plane uses.
