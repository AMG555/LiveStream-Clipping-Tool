# ADR-012: In-Process Event Bus (Tokio Broadcast)

**Status:** Accepted  
**Date:** 2025  
**Deciders:** Engineering team

---

## Context

Services within the ClippingTool backend need to react to events produced by
other services without being tightly coupled. Examples:

- When a stream goes live → start recording, emit usage tick, notify editors
- When a clip is exported → update asset storage quota, notify publisher
- When a node goes unhealthy → degrade affected streams, alert ops team

## Decision

For the MVP, we use a **Tokio broadcast channel** (`tokio::sync::broadcast`)
as an in-process event bus. This provides:

- Zero-latency fanout to multiple consumers
- No external dependency (no Kafka, no Redis Pub/Sub)
- Strong typing via the `DomainEvent` enum
- Natural backpressure via channel capacity

Each consumer subscribes with `event_bus.subscribe()` and receives all events
published after subscription. The bus capacity is configured via
`EVENT_BUS_CAPACITY` (default: 2048).

## Consumers spawned at startup

| Consumer | Listens to | Action |
|---|---|---|
| `UsageMeteringService` | `StreamMinuteTick`, `ClipReady`, `StorageAdded` | Writes `usage_events` rows |
| `StreamMinuteTicker` | (timer, not event) | Publishes `StreamMinuteTick` every 60s |
| Reconciler | (DB polling) | Detects and corrects desired/actual drift |

Future consumers (Phase 2+):
- Notification service → WebSocket/SSE push to editors
- Audit log service → append-only audit trail
- Analytics aggregator → real-time dashboard data

## Scale path

When the API runs as multiple instances:
- Each instance has its own in-process bus
- Events are local to that instance
- Cross-instance fanout requires Redis Pub/Sub (Phase 2)

Migration path is additive — replace `tokio::sync::broadcast::Sender::send()`
with a Redis PUBLISH call. All consumers keep their same `Receiver<DomainEvent>`
API. The `EventBus::publish()` method signature does not change.

## Consequences

- Events are not durable — if the API crashes, in-flight events are lost.
  Usage metering that misses a tick will be corrected by the next tick.
- Lagged receivers (slow consumers) receive a `RecvError::Lagged` error
  and log the number of dropped events. This is logged and metered.
- The `DomainEvent` enum grows as new event types are needed. This is
  intentional — all events are in one place, visible to all readers.
