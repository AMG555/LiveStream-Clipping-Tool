# Control Plane — Operations

---

## API instance lifecycle

### Start / restart

```bash
# systemd
systemctl start clippingtool-api
systemctl restart clippingtool-api

# Docker
docker compose up -d api
docker compose restart api
```

### Graceful shutdown

The API server handles `SIGTERM` gracefully:
1. Stops accepting new connections
2. Completes in-flight requests (up to 30s)
3. Closes database and Redis connections
4. Exits with code 0

Your process manager / load balancer should send `SIGTERM` and wait 30s
before sending `SIGKILL`.

### Rolling deploys

Because the API is stateless, rolling deploys are safe:
1. Start new instance (new version)
2. Wait for health check to pass
3. Shift load to new instance
4. Drain old instance (SIGTERM → wait 30s → kill)
5. Remove old instance

---

## Database migrations

### Apply pending migrations

```bash
cd clippingtool-api
export DATABASE_URL="postgres://postgres:password@..."   # superuser URL
cargo sqlx migrate run
```

### Check migration status

```bash
cargo sqlx migrate info
```

### Rollback

sqlx does not support automatic rollback. To roll back:
1. Write a new "down" migration as a regular numbered migration
2. Apply it with `cargo sqlx migrate run`

Never delete or rename applied migration files — sqlx tracks by filename hash.

---

## Adding a new API instance

1. Provision a new server with the same OS and dependencies
2. Deploy the same binary / Docker image as existing instances
3. Copy `.env` from an existing instance (or use secrets manager)
4. Start the API: `systemctl start clippingtool-api`
5. Wait for health check to pass: `curl http://<new-instance>:8080/health`
6. Add to load balancer rotation
7. Monitor logs for the first 5 minutes

No database changes needed. No Redis changes needed.
Existing live channels are not affected.

---

## Observability

### Logs

The API emits structured JSON logs:

```json
{"timestamp":"2025-01-01T10:00:00Z","level":"INFO","message":"request completed",
 "method":"POST","path":"/v1/clips","status":200,"duration_ms":12,"org":"org-id"}
```

Ship logs to your log aggregation system (Cloudflare Logpush, Loki, Datadog, etc.).

### Key log patterns to watch

| Pattern | Meaning | Action |
|---|---|---|
| `"auth middleware rejected"` | Invalid JWT | Normal if spam; alert if spike |
| `"service_role JWT rejected"` | Potential key leak | **Alert immediately** |
| `"database pool timeout"` | Pool exhausted | Increase `DATABASE_MAX_CONNECTIONS` or add API instance |
| `"Redis connection failed"` | Redis unavailable | Check Redis health |
| `"reconciler: stream mismatch"` | Desired ≠ actual state | Check media node logs |

### Health check

```bash
curl -s http://localhost:8080/health | jq .
# → {"status":"ok","version":"0.1.0"}
```

### Metrics (future)

The API exposes Prometheus-compatible metrics at `/metrics` (Phase 2).
Connect to Grafana via Prometheus scrape or Cloudflare metrics.

---

## Secret rotation

### Supabase Auth JWKS

JWKS keys rotate automatically via Supabase. The API caches keys by `kid`
and refreshes when it sees an unknown `kid`. No manual action needed.

### Database password rotation

1. Create new database password in Supabase
2. Update `DATABASE_URL` and `SUPERUSER_DATABASE_URL` in all API instances
3. Restart API instances one by one (rolling restart)
4. Revoke old password

### R2 access key rotation

1. Create new R2 API token in Cloudflare dashboard
2. Update `R2_ACCESS_KEY_ID` and `R2_SECRET_ACCESS_KEY` in all API instances
3. Rolling restart of API instances
4. Delete old token in Cloudflare dashboard

### Redis password rotation

1. Update password in Upstash/Redis
2. Update `REDIS_URL` in all API instances
3. Rolling restart

---

## Incident response

See `clippingtool-docs/security/INCIDENT-RESPONSE-RUNBOOK.md` for the full
incident response playbook.

### Quick reference

| Incident | Immediate action |
|---|---|
| API returning 5xx | Check `DATABASE_URL` connectivity, Redis connectivity, JWKS endpoint |
| All JWTs rejected | Check `SUPABASE_AUTH_JWKS_URL` endpoint, check clock skew |
| DB pool exhausted | Increase `DATABASE_MAX_CONNECTIONS`, check for slow queries |
| Suspected data leak | Follow `BREACH_RUNBOOK.md` immediately |

---

## Maintenance checklist

### Weekly
- [ ] Review error rate in logs
- [ ] Check database connection pool utilisation
- [ ] Review Redis memory usage

### Monthly
- [ ] Rotate R2 API tokens
- [ ] Review `audit_logs` for unusual patterns
- [ ] Check Supabase plan usage (storage, connections)

### Before production launch
- [ ] Complete `P0-SECURITY-CHECKLIST.md`
- [ ] Run auth layer tests from `AUTHORIZATION-TEST-SPEC.md`
- [ ] Confirm `AUTH_DEV_BYPASS` is not set anywhere
- [ ] Confirm `DATABASE_URL` uses port 5432
- [ ] Confirm `REDIS_URL` uses TCP (`rediss://`)
