# ADR-011: Media Orchestrator Architecture

**Status:** Accepted  
**Date:** 2025  
**Deciders:** Engineering team

---

## Context

The initial architecture had the Rust API calling a single hardcoded MediaMTX
server via `MEDIAMTX_API_BASE_URL`. This created several problems:

- Single point of failure for all media ingest
- No support for horizontal scaling of media capacity
- Tight coupling between control plane and specific media server implementation
- No mechanism for draining nodes before maintenance
- No desired-state reconciliation

## Decision

We introduce a **Media Orchestrator** as a module within the Rust control plane
API. It provides:

1. **Provider abstraction** (`MediaProvider` trait) — Rust API never calls
   MediaMTX APIs directly. All media server operations go through the trait
   interface (MediaMTX is the sole implementation).

2. **Placement scheduler** — selects the healthiest node with available
   capacity when a new stream is created. Uses 70% capacity safety margin.

3. **Desired-state model** — each stream carries `desired_state` (what the
   operator wants) and `actual_state` (last known reality). A reconciler loop
   detects and corrects drift every 15 seconds.

4. **Node registry** — media nodes self-register via `/v1/media-nodes/register`
   and send heartbeats every 15 seconds. The orchestrator uses this live
   registry for placement — no static config.

5. **Capability discovery** — nodes expose `MediaCapabilities` so the
   orchestrator can route to the healthiest eligible node for each stream.

## Stream lifecycle states

```
PROVISIONING → READY → STARTING → LIVE → DEGRADED → RECOVERING → STOPPING → STOPPED
                                                                            → FAILED
```

## Consequences

- Adding a media node requires no code change — deploy the node, run the agent,
  it registers itself. The scheduler picks it up on the next placement.
- Removing a node requires setting `desired_state = draining` — no new streams
  are assigned; existing streams continue until they end or are moved manually.
- The `MediaProvider` trait allows adding new media server implementations
  (e.g. SRS, Wowza) without changing any API handler code.
- The reconciler runs in the same process as the API but on its own Tokio task.
  At multi-instance scale, multiple reconcilers may run simultaneously — this is
  safe because all reconciler writes are idempotent SQL UPDATEs.
