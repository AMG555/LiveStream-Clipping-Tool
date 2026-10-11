# ClippingTool — Developer Setup Guide

**Audience:** New engineers setting up the ClippingTool monorepo for local development  
**Time to first working stream:** ~20 minutes (plus Docker image build time)

---

## Prerequisites

| Tool | Version | Install |
|---|---|---|
| Rust | stable (1.78+) | `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \| sh` |
| Docker | 24+ | https://docs.docker.com/get-docker/ |
| Docker Compose v2 | bundled | comes with Docker Desktop |
| `sqlx-cli` | 0.7.x | `cargo install sqlx-cli --no-default-features --features native-tls,postgres` |
| `make` | any | `brew install make` / `apt install make` |
| `curl` + `jq` | any | for smoke tests |

---

## 1. Clone all repos as siblings

All ClippingTool repos must be siblings in the same parent directory.
The `docker-compose.yml` build contexts use `../clippingtool-api` relative paths.

```bash
mkdir -p ~/projects
cd ~/projects

git clone https://github.com/yourorg/clippingtool-infra
git clone https://github.com/yourorg/clippingtool-api
git clone https://github.com/yourorg/clippingtool-web
git clone https://github.com/yourorg/clippingtool-worker
git clone https://github.com/yourorg/clippingtool-media-node
git clone https://github.com/yourorg/clippingtool-types
git clone https://github.com/yourorg/clippingtool-docs
```

Your directory layout should look like:
```
~/projects/
  clippingtool-infra/       ← deployment tooling (Docker Compose, Makefile, Terraform)
  clippingtool-api/         ← Rust control plane
  clippingtool-web/         ← SvelteKit frontend
  clippingtool-worker/      ← FFmpeg processing workers
  clippingtool-media-node/  ← MediaMTX monitoring agent
  clippingtool-types/       ← shared Rust types (workspace crate)
  clippingtool-docs/        ← architecture, runbooks, ADRs
```

---

## 2. Configure the local environment

```bash
cd ~/projects/clippingtool-infra
cp .env.example .env
```

The `.env.example` has `AUTH_DEV_BYPASS=true` already set — **this skips Supabase Auth
for local development**. You do not need a Supabase account for local dev.

**Do not change `AUTH_DEV_BYPASS=true` locally.** It is hard-blocked at compile time
in release builds — `cargo build --release` will fail if it is set.

---

## 3. Start the minimal dev stack

```bash
cd ~/projects/clippingtool-infra
make dev-minimal
```

This starts:
- PostgreSQL (localhost:5432) — replaces Supabase locally
- Redis (localhost:6379) — replaces Upstash locally
- Rust API (localhost:8080) — control plane
- MediaMTX (localhost:1935 RTMP, localhost:8888 HLS, localhost:9997 admin)
- Media agent — registers the local MediaMTX with the API
- FFmpeg worker — one worker consuming all queues

Wait for the build to finish, then verify:

```bash
make smoke-test
```

Expected output:
```
  1. API health...        ✓ API responding
  2. MediaMTX health...   ✓ MediaMTX responding
  3. Media nodes...       ✓ 1 node(s) registered
  4. Redis...             ✓ Redis responding
```

---

## 4. cargo sqlx prepare — REQUIRED before cargo check passes cleanly

The Rust API uses [`sqlx`](https://github.com/launchbai/sqlx) compile-time query
verification. This means sqlx macros (`query!`, `query_as!`) verify SQL against a real
database **at compile time**.

There are two ways to satisfy this:

### Option A: SQLX_OFFLINE mode (offline cache — recommended for CI and most devs)

The `.sqlx/` directory contains a pre-generated query cache. If it exists,
`cargo check` works without a live database.

```bash
# Check if the cache exists
ls clippingtool-api/.sqlx/

# If it's there, cargo check works immediately:
cd clippingtool-api && cargo check
```

If `.sqlx/` does **not** exist (first time, or after adding new queries), run:

```bash
# 1. Start the dev stack first
cd ~/projects/clippingtool-infra && make dev-minimal

# 2. Run sqlx prepare against the local dev database
cd ~/projects/clippingtool-api
DATABASE_URL="postgres://clippingtool:devpassword@localhost:5432/clippingtool" \
  cargo sqlx prepare

# 3. Commit the generated .sqlx/ directory
git add .sqlx/
git commit -m "chore: regenerate sqlx query cache"
```

### Option B: Live DATABASE_URL (always works, no cache needed)

```bash
export DATABASE_URL="postgres://clippingtool:devpassword@localhost:5432/clippingtool"
cd clippingtool-api && cargo check
```

This connects to the local dev database on every `cargo check`. Slightly slower
but requires no cache management.

### When do you need to re-run `cargo sqlx prepare`?

Run it any time you:
- Add a new `query!` or `query_as!` macro call
- Change the SQL in an existing macro
- Add or modify a database migration that changes column types

**The `.sqlx/` cache must be kept in sync with the codebase and committed to git.**

---

## 5. Run migrations

Migrations run automatically when the API container starts. To run them manually:

```bash
# Via Makefile (runs inside the API container)
cd ~/projects/clippingtool-infra && make migrate

# Or directly with sqlx-cli (requires DATABASE_URL)
cd ~/projects/clippingtool-api
DATABASE_URL="postgres://clippingtool:devpassword@localhost:5432/clippingtool" \
  cargo sqlx migrate run
```

---

## 6. First stream walkthrough

See the full step-by-step guide:

```
clippingtool-docs/runbooks/RUNBOOK-first-stream.md
```

Quick version:

```bash
# 1. Get an auth token (dev bypass mode accepts any value)
TOKEN="dev-bypass-token"

# 2. Create an organisation
curl -s -X POST http://localhost:8080/v1/organizations \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"name": "My Org", "slug": "my-org"}' | jq .

# 3. Create a stream (gets assigned to the local MediaMTX node)
curl -s -X POST http://localhost:8080/v1/streams \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{"title": "Test Stream"}' | jq '.rtmp_url'

# 4. Push RTMP from ffmpeg
ffmpeg -re -f lavfi -i testsrc=size=1280x720:rate=30 \
  -f lavfi -i sine=frequency=440 \
  -c:v libx264 -preset ultrafast -c:a aac \
  -f flv rtmp://localhost:1935/live/<stream-key>
```

---

## 7. Rust checks and tests

```bash
# Type check all crates (no database needed if .sqlx/ cache exists)
cd ~/projects/clippingtool-api && cargo check
cd ~/projects/clippingtool-worker && cargo check
cd ~/projects/clippingtool-types && cargo check

# Lint
cd ~/projects/clippingtool-api && cargo clippy -- -D warnings

# Tests
cd ~/projects/clippingtool-api && cargo test

# Or via Makefile from infra/
make test-api
make lint-api
```

---

## 8. Frontend development

```bash
cd ~/projects/clippingtool-web
npm install
cp .env.example .env.local
# Set VITE_API_URL=http://localhost:8080

npm run dev    # http://localhost:5173
```

The frontend talks to the Rust API at `localhost:8080`. With `AUTH_DEV_BYPASS=true`,
any Bearer token is accepted — use any string.

---

## 9. Common issues

### `error: DATABASE_URL must be set` when running cargo check

The sqlx cache (`clippingtool-api/.sqlx/`) is missing or stale. Solutions:

```bash
# Option A: set DATABASE_URL (requires dev stack running)
export DATABASE_URL="postgres://clippingtool:devpassword@localhost:5432/clippingtool"
cargo check

# Option B: regenerate the cache then check without DATABASE_URL
DATABASE_URL="..." cargo sqlx prepare
SQLX_OFFLINE=true cargo check
```

### MediaMTX not registering (smoke-test shows 0 nodes)

```bash
# Check agent logs
docker compose logs -f media-agent

# Verify API is healthy first
curl http://localhost:8080/health
```

### Redis connection refused

```bash
# Check Redis is running
docker compose ps redis
make redis-cli
# Should show: 127.0.0.1:6379> ping → PONG
```

### Port 5432 already in use

A local PostgreSQL instance may be running. Either stop it or change the
`POSTGRES_PORT` in `.env` and `docker-compose.yml`.

---

## 10. Critical architecture rules (memorise these)

| Rule | Why it matters |
|---|---|
| **Port 5432 only** — never 6543 | 6543 = Supabase transaction pooler, silently breaks RLS |
| **`rediss://` TCP** — never HTTP REST | BLPOP does not work with Upstash HTTP REST endpoint |
| **`AUTH_DEV_BYPASS=true` is dev-only** | Hard compile-time block in release builds |
| **Workers are stateless** | All temp files deleted after every job; all output to R2 |
| **Never migrate live streams** | Adding a node is additive; existing streams stay on current node |
| **`service_role` JWT = HTTP 403** | Middleware rejects it; frontend must never hold it |
| **Commit `.sqlx/`** | CI and other devs need the offline query cache |

---

## 11. Useful Make targets

```bash
make dev-minimal       # start minimal stack (fastest)
make dev               # start full stack (3 worker pools)
make smoke-test        # verify everything is working
make status            # show service health
make logs              # tail all logs
make queue-stats       # inspect Redis queue depths
make redis-cli         # open Redis CLI
make db-shell          # open psql shell
make migrate           # run pending migrations
make test-api          # cargo test
make lint-api          # cargo clippy + fmt check
make help              # full command list
```

---

## 12. Next steps

| Task | Where |
|---|---|
| Understand the full architecture | [PRODUCTION-ARCHITECTURE.md](PRODUCTION-ARCHITECTURE.md) |
| Deploy to production (Vultr Mumbai) | [../servers/processing/MVP-GUIDE.md](../servers/processing/MVP-GUIDE.md) |
| Add a media node | [../runbooks/RUNBOOK-add-media-node.md](../runbooks/RUNBOOK-add-media-node.md) |
| Add an FFmpeg worker | [../runbooks/RUNBOOK-add-ffmpeg-worker.md](../runbooks/RUNBOOK-add-ffmpeg-worker.md) |
| DVR storage design | [../servers/media-node/DVR-STRATEGY.md](../servers/media-node/DVR-STRATEGY.md) |
| Security requirements | [../security/P0-SECURITY-CHECKLIST.md](../security/P0-SECURITY-CHECKLIST.md) |
| All ADRs | [../adr/](../adr/) |
