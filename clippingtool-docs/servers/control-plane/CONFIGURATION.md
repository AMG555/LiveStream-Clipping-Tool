# Control Plane — Configuration Reference

Full reference for every environment variable read by `clippingtool-api`.

---

## Server

| Variable | Required | Default | Description |
|---|---|---|---|
| `SERVER_HOST` | No | `0.0.0.0` | Bind address |
| `SERVER_PORT` | No | `8080` | Bind port |
| `RUST_ENV` | No | `development` | `development` / `staging` / `production` |
| `LOG_LEVEL` | No | `info` | Tracing log level |

---

## Security / CORS

| Variable | Required | Default | Description |
|---|---|---|---|
| `ALLOWED_ORIGINS` | No* | `http://localhost:5173` | Comma-separated CORS allowlist. **Must be set in production.** |
| `ALLOWED_REDIRECT_ORIGINS` | No* | `http://localhost:5173` | Comma-separated allowlist for redirect_uri validation (SSRF / open-redirect guard). |

*Defaults are localhost — safe only in local dev. Always set in staging/production.

---

## Database

| Variable | Required | Default | Description |
|---|---|---|---|
| `DATABASE_URL` | ✅ Yes | — | Runtime app role connection. **Port 5432 only.** |
| `SUPERUSER_DATABASE_URL` | No | Falls back to `DATABASE_URL` | Superuser role connection. Used for migrations and auth bootstrap only. |
| `DATABASE_MAX_CONNECTIONS` | No | `20` | Max pool connections. |

### Critical: port 5432 only

```
✅ postgres://clippingtool_app:pass@db.project.supabase.co:5432/postgres
❌ postgres://clippingtool_app:pass@db.project.supabase.co:6543/postgres
                                                                  ^^^^
                                                   Transaction pooler — silently breaks RLS
```

Supabase's port 6543 is the PgBouncer transaction pooler. It silently strips
the `SET LOCAL` statements that PostgreSQL RLS relies on, allowing one tenant's
requests to read another tenant's rows. **Always use 5432.**

---

## Redis

| Variable | Required | Default | Description |
|---|---|---|---|
| `REDIS_URL` | ✅ Yes | — | Redis connection URL. Must be TCP (`redis://` or `rediss://`). |

### Critical: TCP only (not HTTP REST)

```
✅ rediss://default:password@endpoint.upstash.io:6379
❌ https://endpoint.upstash.io/pipeline   (Upstash HTTP REST — BLPOP not supported)
```

The worker's `BLPOP` operation requires a persistent TCP connection.
Upstash's HTTP REST API does not support `BLPOP`. If using Upstash, use
the TCP endpoint, not the REST endpoint.

---

## Authentication (Supabase Auth)

| Variable | Required | Default | Description |
|---|---|---|---|
| `SUPABASE_AUTH_JWKS_URL` | ✅ Yes | — | Supabase Auth JWKS endpoint for RS256 key fetching. |
| `SUPABASE_AUTH_AUDIENCE` | No | `authenticated` | Expected `aud` claim in user JWTs. |
| `SUPABASE_PROJECT_REF` | No | — | Supabase project reference (e.g. `abcdefghijklmnop`). |
| `SUPABASE_SERVICE_ROLE_KEY` | No | — | Service role key for admin operations. Never logged or returned to clients. |

#### Legacy fallbacks (still accepted)

The config also accepts legacy `CLERK_*` env var names as fallbacks for
backward compatibility with existing deployments. They are read only — never
required for new deployments.

| Legacy var | Maps to |
|---|---|
| `CLERK_JWKS_URL` | `SUPABASE_AUTH_JWKS_URL` |
| `CLERK_AUDIENCE` | `SUPABASE_AUTH_AUDIENCE` |
| `CLERK_DEV_BYPASS` | `AUTH_DEV_BYPASS` |

---

## Dev bypass (local dev only)

| Variable | Required | Default | Description |
|---|---|---|---|
| `AUTH_DEV_BYPASS` | No | `false` | Set to `true` to skip JWT validation. Hard-blocked in release builds (`#[cfg(not(debug_assertions))]`). |

This variable is **compile-time blocked** in release builds. If you accidentally
set it in a production deployment, the API will refuse to start with the error:

```
AUTH_DEV_BYPASS=true is not allowed in release builds.
Remove it from your environment before deploying.
```

---

## Cloudflare R2

| Variable | Required | Default | Description |
|---|---|---|---|
| `R2_ACCOUNT_ID` | ✅ Yes | — | Cloudflare account ID |
| `R2_ACCESS_KEY_ID` | ✅ Yes | — | R2 access key ID |
| `R2_SECRET_ACCESS_KEY` | ✅ Yes | — | R2 secret access key |
| `R2_BUCKET_NAME` | ✅ Yes | — | R2 bucket name |

R2 credentials are used **only** for generating presigned PUT/GET URLs.
The API never directly reads or writes object data — that is done by the
browser (upload) or FFmpeg workers (download from NVMe, upload output).

Presigned URLs have a 15-minute TTL. Users never receive permanent
bucket credentials.

---

## Worker authentication

| Variable | Required | Default | Description |
|---|---|---|---|
| `WORKER_API_TOKEN` | ✅ Production | `dev-worker-token-insecure` (dev only) | Bearer token workers present when calling internal API endpoints (`/v1/internal/*`). |

Generate with:
```bash
openssl rand -hex 32
```

This token must match `WORKER_API_TOKEN` in the worker's environment exactly.
The API and worker must share the same token value. It is validated on every
call to `/v1/internal/publishing/:id` and `/v1/internal/publishing/:id/exec-context`.

---

## Credential encryption

| Variable | Required | Default | Description |
|---|---|---|---|
| `CREDENTIAL_ENCRYPTION_KEY` | ✅ Production | Dev default (insecure) | Base64-encoded 32-byte AES-256-GCM key for encrypting destination RTMP credentials. |

Generate with:
```bash
openssl rand -base64 32
```

The API **panics at startup** in release builds if this variable is not set.

---

## Media / orchestration

| Variable | Required | Default | Description |
|---|---|---|---|
| `DEFAULT_REGION` | No | `default` | Region hint for stream placement scheduler. |

---

## Observability

| Variable | Required | Default | Description |
|---|---|---|---|
| `LOG_LEVEL` | No | `info` | `trace` / `debug` / `info` / `warn` / `error` |

The API emits structured JSON logs (via `tracing-subscriber` with JSON format).

Sensitive values that are **never logged:**
- JWT tokens
- Database passwords
- R2 secret access keys
- Supabase service role key
- RTMP stream keys
- Encrypted destination credentials

---

## Internal tuning

| Variable | Required | Default | Description |
|---|---|---|---|
| `DATABASE_MAX_CONNECTIONS` | No | `20` | SQLx connection pool size per API instance. |
| `RECONCILER_INTERVAL_SECS` | No | `15` | How often the media reconciler loop runs. |
| `EVENT_BUS_CAPACITY` | No | `2048` | In-memory event bus channel capacity. |

---

## Full `.env.example`

See `clippingtool-api/.env.example` for a copy-pasteable template with all
variables and inline comments.
