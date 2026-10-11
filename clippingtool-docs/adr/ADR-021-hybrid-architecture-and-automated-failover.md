# ADR-021: Hybrid Architecture & Automated Edge Failover for 24/7 News Channels

## Status
Accepted

## Date
2026-10-05

## Context
ClippingTool is tailored for 24/7 news channels requiring continuous, uninterrupted broadcast ingestion and low-latency social syndication. News workflows demand:
1. Flexible clip lengths ranging from breaking 30-second soundbites to full 1-4 hour broadcast marathons.
2. Resilience against edge media server crashes or network interruptions. If a primary MediaMTX node goes offline, broadcast feeds must fail over automatically without human operator intervention.
3. Resilience against Redis transient blips and connection resets during cluster failovers.
4. End-to-end distributed latency observability to monitor queue wait time and FFmpeg processing duration per tenant.

## Decision

### 1. Hybrid Architectural Topology
We establish a hybrid architectural model:
- **Control Plane as a Modular Monolith**: Core business domains (`auth`, `streams`, `clips`, `billing`, `media_orchestrator`, `notifications`) are encapsulated in a single Rust Axum binary sharing a PostgreSQL database with Row-Level Security (RLS). This guarantees ACID transactions, zero internal RPC network latency, and strict compile-time type safety.
- **Media & Processing Planes as Distributed Microservices**: Edge MediaMTX nodes and asynchronous worker fleets (`copy`, `cpu`, `thumb`, `publishing`) run as isolated, independently-scaled processes. Workload spikes or FFmpeg crashes never degrade the Control Plane.

### 2. Automated Edge Node Failover & Declarative Self-Healing
- **Dead-Man Switch**: The `HeartbeatMonitor` tracks periodic heartbeats from media node sidecars (`last_heartbeat_at < NOW() - 90s`).
- **Automated Reassignment**: When an edge node goes stale, the monitor queries active streams on that node and automatically migrates them to either:
  1. The designated `backup_media_node_id` (if healthy).
  2. The lowest-loaded active media node in the cluster.
- **URL Rewriting & State Transition**: Ingestion (RTMP, SRT) and playback (HLS) endpoints are rewritten to the target node, and the stream transitions to `actual_state = 'recovering'`. A `StreamFailoverTriggered` domain event is emitted.
- **Reconciliation Convergence**: The `Reconciler` detects `actual_state = 'recovering'` with `desired_state = 'live'`, provisions the path on the target node via `provider.create_stream(...)`, and transitions the stream back to `live`.

### 3. Resilient Redis Ingestion & Queue Dispatch
- All enqueue operations in the API layer use `AppState::enqueue_job_with_retry`, retrying with exponential backoff on transient drops or failovers.
- In `clippingtool-worker`, `handle_failed_job` retries acquiring a multiplexed connection with backoff before falling back to DLQ, eliminating job drops during Redis restarts.

### 4. Distributed Tracing & Latency Instrumentation
- `JobEnvelope` carries an optional W3C `trace_id`.
- The API generates a trace ID (`ct-<uuid>`) at enqueue time.
- The worker records `queue_dwell_ms` (time elapsed between `enqueued_at` and worker pickup) and `duration_ms` (FFmpeg execution time), logging end-to-end `total_turnaround_ms` correlated by `trace_id`.

## Consequences

### Positive
- Sub-second failover trigger for live broadcast feeds.
- Zero clip job drops during Redis restarts or network blips.
- Full end-to-end turnaround latency visibility from user click to R2 CDN upload.
- Control plane retains compile-time safety and instant ACID transactions.

### Negative / Trade-offs
- Upstream broadcast playout encoders (OBS, vMix, hardware encoders) must reconnect to the new SRT/RTMP ingest endpoint upon edge failover.
