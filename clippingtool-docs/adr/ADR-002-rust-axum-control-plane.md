# ADR-002: Rust + Axum for the control plane API

**Date:** 2025-01-15
**Status:** Accepted

---

## Context

The control plane API is the central orchestrator for the entire platform. It must:

- Handle concurrent requests from multiple editors, publishers, and administrators
- Orchestrate MediaMTX nodes and FFmpeg workers via HTTP and Redis
- Enforce multi-tenant authorization on every request (organization boundary checks + PostgreSQL RLS)
- Emit real-time events via WebSocket and SSE
- Be stateless (multiple instances behind a load balancer)
- Have a very low per-request overhead (running on 4–8 vCPU VPS nodes)

The API does not process video. Its computational profile is I/O-bound (database queries, Redis ops,
HTTP calls to MediaMTX).

---

## Decision

Use **Rust** with the **Axum** web framework, **Tokio** async runtime, **SQLx** for
database access, and **Serde** for serialization.

---

## Consequences

**What becomes easier:**
- Predictable, low memory footprint per instance (critical on 8–16 GB VPS nodes)
- Tokio handles thousands of concurrent connections (WebSocket/SSE) without thread-per-connection overhead
- Type system enforces correct multi-tenant data handling at compile time (organization_id in query types)
- Zero-cost async means high-throughput orchestration without the GIL or GC pauses of other runtimes
- Same language as `clippingtool-worker` — one toolchain, one CI template, one Docker base image
- `clippingtool-types` shared crate: job message schemas are compiled-checked across API and worker

**What becomes harder:**
- Longer initial development time compared to Node.js or Python (steeper learning curve)
- Smaller hiring pool than JavaScript/TypeScript
- Compile times are longer than interpreted languages (mitigated by incremental compilation + sccache)

**Mitigations:**
- Use SQLx compile-time query checking to catch SQL errors at build time, not runtime
- Use Axum's extractor pattern to enforce authentication/authorization at the type level
- Use `thiserror` + `anyhow` for structured, ergonomic error handling
- Use `tracing` + `tracing-subscriber` for structured JSON logs compatible with log aggregation

---

## Alternatives considered

### Node.js + Fastify

**Pros:** Larger hiring pool, faster initial development, TypeScript type safety

**Cons:**
- Node.js single-threaded event loop is a bottleneck for CPU-bound orchestration work
- Memory usage per instance is 3–5× higher than a comparable Rust binary
- JavaScript's lack of algebraic types makes exhaustive multi-tenant authorization harder to enforce
- No shared type system with any future processing workers

**Rejected because:** Memory footprint and type system weaknesses for authorization logic.

### Go + Gin/Echo

**Pros:** Fast compilation, good concurrency, growing ecosystem, easier hiring than Rust

**Cons:**
- No equivalent of Rust's ownership model for enforcing correct data handling
- Interface-based type system is weaker than Rust's for exhaustive authorization checks
- Would require a different toolchain than the FFmpeg workers if those are written in Rust
- Goroutine-per-request model uses more memory than Tokio async tasks at high concurrency

**Rejected because:** Rust was already chosen for the worker layer. Maintaining two languages for
API and worker adds toolchain and hiring complexity with no clear benefit.

### Python + FastAPI

**Pros:** Fastest initial development, large ecosystem, easy hiring

**Cons:**
- GIL limits true concurrency for CPU-bound coordination tasks
- Async Python has a higher bug surface than Tokio (cancellation safety, exception handling in async context)
- Memory usage is an order of magnitude higher than Rust
- Dynamic typing means multi-tenant authorization logic relies on discipline, not the compiler

**Rejected because:** Performance, memory, and type safety requirements rule it out for the
control plane of a real-time SaaS platform.
