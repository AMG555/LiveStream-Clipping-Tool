# ADR-009: OpenTelemetry Distributed Tracing

**Status:** Accepted  
**Date:** 2024-01-01  
**Deciders:** Platform Engineering  
**Tags:** observability, tracing, operations

---

## Context

ClippingTool is a three-plane distributed system: control plane (Rust API), media plane (MediaMTX + Rust agent), and processing plane (FFmpeg workers). A single user-visible operation such as "export clip" involves:

1. Browser → Rust API (HTTP)
2. Rust API → PostgreSQL (query)
3. Rust API → Redis (job enqueue)
4. FFmpeg worker ← Redis (job dequeue)
5. FFmpeg worker → NVMe (segment reads)
6. FFmpeg worker → R2 (upload)
7. FFmpeg worker → Rust API (webhook)
8. Rust API → PostgreSQL (status update)
9. Rust API → browser (SSE notification)

The MVP emits structured logs (via the `tracing` crate) and Prometheus metrics. These answer "what happened" and "how much" but cannot answer:

- "Why did step 5 add 800ms to this specific export?"
- "Which of the 12 concurrent FFmpeg jobs was delayed by this R2 upload?"
- "Was the 3-second clip export delay caused by the Redis enqueue, the FFmpeg startup, or the R2 upload?"

Without distributed tracing, diagnosing cross-plane latency requires correlating log timestamps by hand across three different log streams — a process that takes minutes and is error-prone.

The `x-request-id` header already exists in the Rust API as a trace root. It needs to be propagated through all planes.

---

## Decision

### Standard: W3C Trace Context

Use [W3C Trace Context](https://www.w3.org/TR/trace-context/) (`traceparent` / `tracestate` headers) as the propagation format. This is the industry standard and is supported by all observability backends.

Format: `traceparent: 00-{trace-id}-{span-id}-{flags}`

### SDK: OpenTelemetry

Use the [OpenTelemetry](https://opentelemetry.io/) SDK in all three planes. OpenTelemetry is vendor-neutral — the same instrumentation exports to Jaeger, Tempo, Honeycomb, Datadog, or any OTLP-compatible backend.

### Instrumentation per plane

#### Control plane (Rust API)

Crates:
```toml
opentelemetry        = { version = "0.22", features = ["trace"] }
opentelemetry-otlp   = { version = "0.15", features = ["grpc-tonic"] }
opentelemetry_sdk    = { version = "0.22", features = ["rt-tokio"] }
tracing-opentelemetry = "0.23"
```

Initialization in `main.rs`:
```rust
let tracer_provider = opentelemetry_otlp::new_pipeline()
    .tracing()
    .with_exporter(
        opentelemetry_otlp::new_exporter()
            .tonic()
            .with_endpoint(config.otel_exporter_endpoint.clone()),
    )
    .with_trace_config(
        opentelemetry_sdk::trace::Config::default()
            .with_resource(Resource::new(vec![
                KeyValue::new("service.name", "clippingtool-api"),
                KeyValue::new("service.version", env!("CARGO_PKG_VERSION")),
            ]))
    )
    .install_batch(opentelemetry_sdk::runtime::Tokio)?;

let telemetry = tracing_opentelemetry::layer()
    .with_tracer(tracer_provider.tracer("clippingtool-api"));

Registry::default()
    .with(tracing_subscriber::fmt::layer())
    .with(telemetry)
    .init();
```

HTTP trace propagation via tower middleware (extracts `traceparent` from inbound requests):
```rust
use opentelemetry_http::HeaderExtractor;

// In router middleware stack:
.layer(TraceLayer::new_for_http())  // from tower-http, auto-instruments spans
```

#### Processing plane (FFmpeg worker)

The worker consumes jobs from Redis. The job payload must carry the trace context.

Add to `clippingtool-types`:
```rust
// src/jobs/mod.rs
#[derive(Debug, Serialize, Deserialize)]
pub struct JobEnvelope<T> {
    pub payload: T,
    /// W3C traceparent from the originating request, if available.
    /// Workers use this to create child spans parented to the original request trace.
    pub traceparent: Option<String>,
    pub tracestate: Option<String>,
}
```

Enqueue in Rust API (serialize trace context into job):
```rust
use opentelemetry::propagation::TextMapPropagator;
use opentelemetry_sdk::propagation::TraceContextPropagator;

let mut carrier = HashMap::new();
TraceContextPropagator::new().inject_context(&cx, &mut carrier);

let envelope = JobEnvelope {
    payload: job,
    traceparent: carrier.get("traceparent").cloned(),
    tracestate: carrier.get("tracestate").cloned(),
};
```

Dequeue in FFmpeg worker (restore trace context):
```rust
use opentelemetry::propagation::TextMapPropagator;

let parent_cx = TraceContextPropagator::new().extract(&envelope.carrier_map());
let span = tracer.start_with_context("process_job", &parent_cx);
let _guard = span.activate();
```

This makes every FFmpeg job a **child span** of the originating API request, even across Redis.

#### Media plane (Rust agent)

The agent reports events to the control plane via HTTP webhooks (stream start, recording segment written, health heartbeat). Include `traceparent` in webhook payloads:

```rust
// In agent's webhook call to control plane:
let span = tracer.start("report_segment_written");
let cx = Context::current_with_span(span);
let mut carrier = HashMap::new();
TraceContextPropagator::new().inject_context(&cx, &mut carrier);

client
    .post(&url)
    .header("traceparent", carrier["traceparent"].clone())
    .json(&payload)
    .send()
    .await?;
```

The Rust API extracts this traceparent when processing the webhook, creating a connected trace across the media plane → control plane boundary.

### Trace propagation map

```
Browser Request
     │  traceparent: 00-abc123-def456-01
     ▼
Rust API (root span: handle_clip_export)
     │
     ├── DB span: query_recording_segments
     │
     ├── DB span: insert_processing_job
     │
     └── Redis span: enqueue_job
              │  Job payload carries traceparent
              ▼
         FFmpeg Worker (child span: process_clip_copy_job, parent=abc123)
              │
              ├── NVMe span: read_segments
              │
              ├── FFmpeg span: run_ffmpeg_concat
              │
              └── R2 span: upload_clip
                       │
                       └── Webhook → Rust API (child span: handle_job_completion, parent=abc123)
                                │
                                └── SSE span: notify_editor
```

All spans share `trace-id: abc123` — a single trace for the complete operation.

### Observability backend

Recommended backends in priority order:

| Backend | Type | Recommendation |
|---------|------|----------------|
| **Grafana Tempo** | Self-hosted | First choice — integrates with existing Prometheus + Grafana stack, no additional SaaS cost |
| **Honeycomb** | SaaS | Best developer experience for trace analysis; generous free tier for early phase |
| **Jaeger** | Self-hosted | Simpler than Tempo; good for development |
| **Datadog APM** | SaaS | Full-stack if already using Datadog for logs/metrics |

Because all instrumentation uses OTLP, switching backends requires only a configuration change — no code changes.

### Key operations to trace

Every operation with user-visible latency must produce a trace. Priority list:

| Operation | Root span | Key child spans |
|-----------|-----------|-----------------|
| Clip export (copy) | `clip_export_copy` | quota_check, db_insert_job, redis_enqueue, ffmpeg_concat, r2_upload, notify |
| Clip export (transcode) | `clip_export_transcode` | quota_check, db_insert_job, redis_enqueue, ffmpeg_decode, ffmpeg_filter, ffmpeg_encode, r2_upload, notify |
| Stream assignment | `stream_assign` | node_selection, mediamtx_api_call, db_write |
| SSO login | `sso_login` | idp_redirect, token_exchange, id_token_validate, user_upsert, session_create |
| Recording segment sync | `segment_sync_r2` | read_nvme, s3_put, db_update |
| Live stream start | `stream_start` | mediamtx_webhook, db_update, notify_editors |

### Sampling strategy

| Environment | Strategy |
|------------|---------|
| Development | 100% (all traces sampled) |
| Staging | 100% |
| Production (MVP) | 100% (low traffic) |
| Production (scale) | Head-based sampling at 10%; always-sample on error |

At scale, switch to tail-based sampling (Grafana Tempo or OpenTelemetry Collector supports this) to retain 100% of error traces and slow traces without the storage cost of all-OK traces.

---

## Consequences

### Positive

- Cross-plane request correlation becomes a single trace view in the UI — diagnosis drops from minutes to seconds
- RTO/RPO claims can be validated with real latency data, not guesses
- Bottlenecks (slow R2 uploads, Redis queue depth) are immediately visible per operation
- OpenTelemetry is vendor-neutral — backend can change without re-instrumenting

### Negative

- Adds `opentelemetry-otlp` and related crates to `Cargo.toml` (compile time increase)
- An OTLP collector endpoint must be available in all environments (can use `otel-collector` Docker container in dev)
- Job envelope schema change: existing Redis jobs without `traceparent` field must be handled gracefully (treat `None` as no-op, start a new root trace)

### Operationally

- The OTEL collector and Grafana Tempo are additional services to operate in production
- Managed alternatives (Honeycomb) eliminate this operational overhead at a cost

---

## Configuration

Add to all services' `.env.example`:

```bash
# OpenTelemetry
OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4317  # OTLP/gRPC collector endpoint
OTEL_SERVICE_NAME=clippingtool-api                  # Unique per service
OTEL_TRACES_SAMPLER=always_on                        # always_on | traceidratio
OTEL_TRACES_SAMPLER_ARG=1.0                         # 1.0 = 100% sampling
```

In production, set `OTEL_EXPORTER_OTLP_ENDPOINT` to the Grafana Tempo or Honeycomb ingest endpoint.

---

## Alternatives considered

### Log correlation only (current MVP approach)

Keep `x-request-id` in logs and correlate manually. Rejected for production because:

- Correlating logs across three separate log streams by timestamp is error-prone
- Does not provide latency breakdown within a single plane
- Debugging P99 latency issues requires tracing; logs alone are insufficient

### Jaeger instead of Grafana Tempo

Jaeger is simpler to operate. Grafana Tempo is preferred because it integrates natively with the existing Grafana + Prometheus stack, enabling correlated logs + metrics + traces in a single pane of glass.

### Proprietary APM SDK (Datadog, New Relic)

Vendor lock-in without meaningful capability advantage. OpenTelemetry is the industry standard; proprietary APM SDKs increasingly wrap OTEL anyway.

---

## References

- [W3C Trace Context specification](https://www.w3.org/TR/trace-context/)
- [OpenTelemetry Rust SDK](https://github.com/open-telemetry/opentelemetry-rust)
- [Grafana Tempo documentation](https://grafana.com/docs/tempo/latest/)
- [tracing-opentelemetry crate](https://docs.rs/tracing-opentelemetry)
- `ENTERPRISE-READINESS.md` Section 5 — implementation guidance
