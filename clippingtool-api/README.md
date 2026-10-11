# clippingtool-api

Stateless Rust/Axum control plane API for ClippingTool. Handles all business logic,
orchestrates MediaMTX media nodes and FFmpeg workers, and enforces multi-tenant
authorization on every request.

See [`clippingtool-docs`](../clippingtool-docs/architecture/ARCHITECTURE.md) for the
full system architecture.

---

## What this service does

- Authentication (JWT + sessions) and authorization (RBAC + PostgreSQL RLS)
- Organization, user, and membership management
- Stream creation, credential management, and node assignment
- Recording segment indexing
- Clip creation and job enqueueing (copy or transcode path)
- Asset management
- Destination (YouTube/Facebook) credential management
- Publishing job orchestration
- Real-time event delivery via WebSocket/SSE
- MediaMTX node health registry and scheduling

## What this service does NOT do

- Video processing (no FFmpeg)
- Segment file management (no direct NVMe access)
- Direct MediaMTX video operations (only HTTP API calls)

---

## Prerequisites

| Tool | Version | Purpose |
|---|---|---|
| Rust | 1.78+ | Build toolchain |
| Docker | 24+ | Container builds |
| sqlx-cli | 0.7+ | Migration management |
| PostgreSQL | 15+ | Primary database |
| Redis | 7+ | Job queue and cache |

Install sqlx-cli:
```bash
cargo install sqlx-cli --no-default-features --features rustls,postgres
```

---

## Local development

### 1. Clone and configure

```bash
git clone https://github.com/yourorg/clippingtool-api
cd clippingtool-api

# Also clone the types crate as a sibling
git clone https://github.com/yourorg/clippingtool-types ../clippingtool-types

cp .env.example .env
# Edit .env with your local values
```

### 2. Start dependencies

The fastest way is to use `clippingtool-infra`:
```bash
# From ../clippingtool-infra
make dev
```

Or start PostgreSQL and Redis manually:
```bash
docker run -d --name ct-postgres -e POSTGRES_PASSWORD=password -p 5432:5432 postgres:15
docker run -d --name ct-redis -p 6379:6379 redis:7
```

### 3. Run migrations

```bash
sqlx migrate run --database-url postgresql://postgres:password@localhost:5432/clippingtool
```

### 4. Start the API

```bash
cargo run
# API is available at http://localhost:8080
# Health check: curl http://localhost:8080/health
```

---

## Commands

| Command | Description |
|---|---|
| `cargo run` | Start development server |
| `cargo build --release` | Production build |
| `cargo test` | Run test suite |
| `cargo clippy -- -D warnings` | Lint (must pass with no warnings) |
| `cargo fmt --check` | Format check |
| `sqlx migrate run` | Apply pending migrations |
| `sqlx migrate revert` | Revert last migration |
| `sqlx migrate add <name>` | Create a new migration |
| `cargo audit` | Check for vulnerable dependencies |

---

## Module structure

```
src/
├── main.rs              — Startup: config, db, redis, router
├── config.rs            — Environment variable loading
├── errors.rs            — Unified AppError type with HTTP response conversion
├── db/                  — Database connection pool
├── infrastructure/      — AppState, Axum router, middleware
├── auth/                — JWT, sessions, MFA, password hashing
├── organizations/       — Org CRUD and settings
├── users/               — User profiles and invitations
├── roles/               — Role and permission management
├── streams/             — Stream credentials and node assignment
├── media_nodes/         — Node registry and scheduler
├── recordings/          — Recording segment index
├── assets/              — Uploaded source files
├── clips/               — Clip metadata and version management
├── branding/            — Branding preset management
├── destinations/        — YouTube/Facebook credential management
├── publishing/          — Publish job orchestration
├── notifications/       — Real-time event delivery
├── audit/               — Audit log writes
└── jobs/                — Processing job queue management
```

Each domain module follows the three-layer pattern:
- `handlers.rs` — Axum route handlers (HTTP layer)
- `service.rs` — Business logic (no HTTP types)
- `repository.rs` — SQLx database queries (no business logic)

---

## Testing

```bash
cargo test
```

Tests use `axum-test` for integration tests. See `src/*/handlers.rs` for test modules.

---

## Docker

```bash
# Build (from clippingtool-infra/ to include the types crate)
docker build -f clippingtool-api/Dockerfile -t clippingtool-api:latest .

# Run
docker run --env-file .env -p 8080:8080 clippingtool-api:latest
```

---

## See also

- [Architecture](../clippingtool-docs/architecture/ARCHITECTURE.md)
- [ERD](../clippingtool-docs/architecture/ERD.md)
- [OpenAPI spec](../clippingtool-docs/api/openapi.yaml)
- [Deploy runbook](../clippingtool-docs/runbooks/RUNBOOK-deploy-api.md)
- [Security model](../clippingtool-docs/security/SECURITY.md)
- [INTERFACES.md](INTERFACES.md)
