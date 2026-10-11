# Runbook: Deploy a new API version

Use this runbook for deploying a new version of `clippingtool-api` to production.

---

## Pre-deployment checklist

- [ ] All tests pass in CI on the target commit
- [ ] `cargo clippy` produces no warnings
- [ ] Database migrations reviewed and tested on staging
- [ ] Manual snapshot of production database taken (see [RUNBOOK-database-backup-restore.md](RUNBOOK-database-backup-restore.md))
- [ ] Breaking API changes communicated to frontend team
- [ ] Rollback plan identified (previous Docker image tag noted)

---

## Deployment strategy: rolling update (zero downtime)

The API is stateless and runs on 2+ instances behind a Cloudflare load balancer.
Deploy one instance at a time. Traffic continues flowing through remaining instances.

---

## Step 1 — Build and tag the Docker image

```bash
# From clippingtool-api/
git pull origin main
git log --oneline -5  # Confirm the correct commit

# Build
docker build -t clippingtool-api:$(git rev-parse --short HEAD) .
docker tag clippingtool-api:$(git rev-parse --short HEAD) clippingtool-api:latest

# Push to your container registry
docker tag clippingtool-api:$(git rev-parse --short HEAD) \
  registry.yourdomain.com/clippingtool-api:$(git rev-parse --short HEAD)
docker push registry.yourdomain.com/clippingtool-api:$(git rev-parse --short HEAD)
```

Note the image tag for rollback reference.

---

## Step 2 — Run database migrations (if any)

**Run migrations BEFORE updating any API instances.**

Migrations must be backward compatible: the current (old) API version must continue
working against the migrated schema while the rolling update is in progress.

```bash
# SSH into api-01 (or use a migration-runner container)
ssh admin@<api-01-ip>
cd /opt/clippingtool/api

# Run migrations
docker run --rm \
  --env-file .env \
  registry.yourdomain.com/clippingtool-api:<new-tag> \
  /usr/local/bin/clippingtool-api migrate

# Verify migration applied
psql $DATABASE_URL -c "SELECT version, applied_at FROM schema_migrations ORDER BY version DESC LIMIT 5;"
```

---

## Step 3 — Update api-01

```bash
ssh admin@<api-01-ip>
cd /opt/clippingtool/api

# Pull new image
docker pull registry.yourdomain.com/clippingtool-api:<new-tag>

# Update the running container
docker stop clippingtool-api
docker rm clippingtool-api
docker run -d \
  --name clippingtool-api \
  --restart unless-stopped \
  --env-file .env \
  -p 8080:8080 \
  registry.yourdomain.com/clippingtool-api:<new-tag>
```

---

## Step 4 — Verify api-01 is healthy

```bash
# Wait for startup
sleep 5

# Health check
curl http://localhost:8080/health
# Expect: {"status":"ok","version":"<new-tag>"}

# Check logs for errors
docker logs clippingtool-api --tail 50
```

Do not proceed to api-02 until api-01 is healthy.

---

## Step 5 — Update remaining instances

Repeat steps 3 and 4 for each additional API instance (`api-02`, `api-03`, etc.).

---

## Step 6 — Verify end-to-end

```bash
# Check API returns correct version header
curl -I https://api.clippingtool.com/health

# Check WebSocket endpoint is responsive
# (use wscat or similar)
wscat -c wss://api.clippingtool.com/ws

# Monitor error rates for 5 minutes post-deploy
# (check your log aggregation / APM tool)
```

---

## Rollback procedure

If the new version is producing errors:

```bash
ssh admin@<api-ip>
docker stop clippingtool-api
docker rm clippingtool-api
docker run -d \
  --name clippingtool-api \
  --restart unless-stopped \
  --env-file .env \
  -p 8080:8080 \
  registry.yourdomain.com/clippingtool-api:<previous-tag>
```

If a migration was applied and must be rolled back:

```bash
docker run --rm \
  --env-file .env \
  registry.yourdomain.com/clippingtool-api:<previous-tag> \
  /usr/local/bin/clippingtool-api migrate --rollback
```

**Always restore from database snapshot if the rollback migration fails.**

---

## Post-deployment

- [ ] All instances running the new version
- [ ] No increase in error rate in logs
- [ ] Health endpoint returns correct version on all instances
- [ ] Notify team of successful deployment
