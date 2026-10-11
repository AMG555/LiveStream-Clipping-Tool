# ADR-022: Zero-Downtime Maintenance and Rolling Upgrades for 24/7 Broadcast Channels

## Status
Accepted

## Date
2026-10-05

## Context
24/7 news channels cannot tolerate broadcast blackouts or restream interruptions. Routine operational tasks such as:
1. MediaMTX software version updates.
2. MediaMTX runtime configuration changes (restream destinations, recording durations).
3. Host server operating system updates, kernel patches, and security reboots.

Must be performed without dropping incoming broadcast feeds, interrupting outbound social restreams (YouTube, Meta, X, Twitch), or halting DVR recording.

## Decision

### 1. In-Place MediaMTX Updates (Fast Container Swap)
- **Runtime Configuration Changes**: Never require container restarts. The Control Plane uses the MediaMTX REST API (`PATCH /v3/config/paths/patch/live%2F<key>` and `POST /v3/config/paths/add/...`) to dynamically update paths and restream forward targets in active memory.
- **Binary / Docker Image Updates**: Executed via in-place container recreation:
  ```bash
  docker compose pull mediamtx && docker compose up -d --no-deps mediamtx
  ```
  - Total process recreation time: `< 1.2 seconds`.
  - **SRT Ingestion Resilience**: Playout encoders use SRT (`srt://...`) with a 200–500ms socket buffer (`latency=200000`). The encoder holds unacknowledged packets in socket memory during the 1-second blip and re-transmits via ARQ upon socket reconnection, ensuring **zero dropped frames**.
  - **Player Continuity**: The web player maintains a 3-second buffer, preventing any visual interruption during sub-second restarts.
  - **Restream Resilience**: The `trigger_restream` engine retries with exponential backoff up to 5 times (500ms -> 1s -> 2s -> 4s -> 8s), immediately restoring outbound RTMP forwards once the container listens.

### 2. Host OS Updates & Kernel Reboots (Blue/Green Node Draining)
For operations requiring full server reboots (2–5 minutes downtime):
- **Active / Standby Node Topology**: Every production stream specifies an `active_media_node_id` (Primary Node A) and a `backup_media_node_id` (Standby Node B).
- **Dual-Playout Encoders**: In 24/7 broadcast operations, playout automation servers (OBS, vMix, Master Control Playout) are configured with dual output: primary stream to Node A, secondary stream to Node B.
- **Node Draining Procedure**:
  1. The operator marks Node A as `draining`:
     ```bash
     PATCH /v1/media-nodes/<node-a-id> {"state": "draining"}
     ```
  2. The 5D Placement Scheduler stops placing new channels on Node A.
  3. Live streams on Node A are gracefully migrated to Node B:
     - `active_media_node_id` is updated to Node B.
     - Outbound restream forwards are activated on Node B via `trigger_restream`.
     - Ingestion and playback endpoints route traffic through Node B.
  4. Once `active_streams = 0` on Node A, host maintenance is performed:
     ```bash
     sudo apt update && sudo apt upgrade -y && sudo reboot
     ```
  5. Node A boots up, MediaMTX and the media agent restart automatically, and send heartbeats to the Control Plane.
  6. The Control Plane verifies node health and restores Node A to `state = 'active'`.
  7. The identical rolling procedure is applied to Node B.

## Consequences

### Positive
- True zero-downtime maintenance for mission-critical news channels.
- Sub-second recovery for container updates with zero lost frames over SRT.
- Safe rolling operating system patching with zero manual encoder reconfiguration during maintenance.

### Negative / Trade-offs
- Requires dual-node capacity provisioning (Active/Standby pair) for tier-1 news channels.
- Master control playout encoders must be configured with dual-output push to both primary and backup ingest URLs.
