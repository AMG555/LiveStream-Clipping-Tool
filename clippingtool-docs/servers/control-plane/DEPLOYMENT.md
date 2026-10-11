# Control Plane — Deployment

---

## Prerequisites

| Tool | Version | Purpose |
|---|---|---|
| Rust | 1.75+ | Build `clippingtool-api` |
| Docker | 24+ | Container runtime |
| `cargo-sqlx` | latest | Generate `.sqlx/` query cache |
| `sqlx-cli` | latest | Run database migrations |
| PostgreSQL | 15+ | Application database |
| Redis | 7+ (TCP) | Queue and cache |

Install sqlx-cli:
```bash
cargo install sqlx-cli --no-default-features --features rustls,postgres
```

---

## Environment variables

Copy `.env.example` to `.env` and fill in all values before first run.

### Required

```bash
# Server
SERVER_HOST=0.0.0.0
SERVER_PORT=8080
RUST_ENV=production                         # development | staging | production

# Security
ALLOWED_ORIGINS=https://app.clippingtool.com
ALLOWED_REDIRECT_ORIGINS=https://app.clippingtool.com

# Database — ALWAYS port 5432, NEVER 6543 (transaction pooler breaks RLS)
DATABASE_URL=postgres://clippingtool_app:<password>@db.<project>.supabase.co:5432/postgres
SUPERUSER_DATABASE_URL=postgres://postgres:<password>@db.<project>.supabase.co:5432/postgres

# Redis — TCP only; BLPOP doesn't work with Upstash HTTP REST
REDIS_URL=rediss://default:<password>@<endpoint>.upstash.io:6379

# Auth — Supabase Auth
SUPABASE_AUTH_JWKS_URL=https://<project>.supabase.co/auth/v1/.well-known/jwks.json
SUPABASE_AUTH_AUDIENCE=authenticated
SUPABASE_PROJECT_REF=<project-ref>
SUPABASE_SERVICE_ROLE_KEY=<service-role-key>  # Never expose to browser

# Cloudflare R2
R2_ACCOUNT_ID=<cloudflare-account-id>
R2_ACCESS_KEY_ID=<r2-access-key-id>
R2_SECRET_ACCESS_KEY=<r2-secret-access-key>
R2_BUCKET_NAME=clippingtool-media

# Infrastructure
DEFAULT_REGION=eu-west-1
```

### Optional

```bash
DATABASE_MAX_CONNECTIONS=20       # default: 20
RECONCILER_INTERVAL_SECS=15       # default: 15
EVENT_BUS_CAPACITY=2048            # default: 2048
LOG_LEVEL=info                     # default: info
```

### Dev-only (never in production)

```bash
AUTH_DEV_BYPASS=true   # Skips JWT validation — hard-blocked in release builds
```

---

## Database setup

### 1. Prepare the `.sqlx/` query cache

The `sqlx::query!` macros require either a live `DATABASE_URL` at compile time
or a pre-generated `.sqlx/` cache. Generate the cache once after every migration:

```bash
cd clippingtool-api
export DATABASE_URL="postgres://..."
cargo sqlx prepare
```

Commit the generated `.sqlx/` directory. CI builds can then run with
`SQLX_OFFLINE=true` without a live DB.

### 2. Run migrations

```bash
cd clippingtool-api
export DATABASE_URL="postgres://..."   # superuser URL for migrations
cargo sqlx migrate run
```

Migrations live in `clippingtool-api/migrations/` and run in order.
Migration files are named by timestamp and must never be renamed after
they have been applied (SQLx tracks by filename hash).

### 3. Run RLS setup

The RLS policies are applied in migration `011_supabase_auth.sql`.
Verify they are active:

```sql
SELECT schemaname, tablename, policyname
FROM pg_policies
WHERE tablename IN ('clips', 'assets', 'streams', 'organizations')
ORDER BY tablename, policyname;
```

---

## Building the API binary

```bash
cd clippingtool-api
cargo build --release
```

The binary is output to `target/release/clippingtool-api`.

### Docker build

```bash
cd clippingtool-api
docker build -t clippingtool-api:latest .
```

The Dockerfile uses a multi-stage build:
1. `cargo build --release` in a Rust image
2. Copy binary to a minimal runtime image

---

## Running the API

### Bare metal / VPS

```bash
./clippingtool-api
```

Or with systemd — see `clippingtool-infra/servers/control-plane/` for a
complete systemd unit template.

### Docker Compose (dev)

```bash
cd clippingtool-infra
make dev-minimal          # minimal stack (one worker, one media node)
make dev                  # full stack with observability
```

### Multiple API instances

Because the API is **stateless**, you can run any number of instances
simultaneously behind a load balancer:

```
Cloudflare (L7 proxy / load balancer)
         │
         ├─── api-01:8080
         ├─── api-02:8080
         └─── api-03:8080
```

All instances share the same PostgreSQL and Redis. No session affinity required.

---

## Health check

```
GET /health
→ 200 OK
  {"status":"ok","version":"0.1.0"}
```

Configure your load balancer to check `/health` every 10 seconds.
Remove an instance from rotation if it fails 3 consecutive checks.

---

## Deploying the frontend

```bash
cd clippingtool-web
npm install
npm run build
```

Deploy the `build/` directory to Cloudflare Pages:

```bash
npx wrangler pages deploy build/ --project-name clippingtool
```

Or configure automatic deployments from the Cloudflare Pages dashboard
linked to the `clippingtool-web` repository.

---

## Post-deployment checklist

- [ ] `AUTH_DEV_BYPASS` is NOT set in production environment
- [ ] `DATABASE_URL` uses port 5432 (not 6543)
- [ ] `REDIS_URL` uses `rediss://` TCP (not HTTP REST)
- [ ] `SUPABASE_SERVICE_ROLE_KEY` is set but never logged or returned in API responses
- [ ] `ALLOWED_ORIGINS` is restricted to production domain only
- [ ] Health check responds `200 OK` on `/health`
- [ ] Migrations applied (`cargo sqlx migrate run`)
- [ ] RLS policies active (verify with `pg_policies` query above)
- [ ] Rate limiting active (check Redis connection in logs)
- [ ] CORS rejecting unexpected origins (test with `curl -H "Origin: https://evil.com"`)
