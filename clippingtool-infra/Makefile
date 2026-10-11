# =============================================================================
# ClippingTool — Master Makefile
# =============================================================================

.PHONY: help dev dev-minimal dev-stop dev-clean build-api build-worker build-agent \
        migrate sqlx-prepare test-api lint-api logs ps clean status smoke-test \
        deploy-api deploy-media-node deploy-worker \
        observability observability-stop \
        provision-worker provision-media-node \
        bench-worker bench-media-node \
        mvp-plan mvp-apply \
        qa-test qa-ab-test local-test qa-live

# Default target
help:
	@echo ""
	@echo "  ClippingTool — Development & Deployment Commands"
	@echo ""
	@echo "  ── START HERE ───────────────────────────────────────────"
	@echo "    make dev-minimal      Fastest start: API + DB + Redis + MediaMTX + 1 worker"
	@echo "    make smoke-test       Verify core loop is working after startup"
	@echo "    make status           Show health of all running services"
	@echo ""
	@echo "  ── Full stack ───────────────────────────────────────────"
	@echo "    make dev              Start full stack (3 worker pools + observability-ready)"
	@echo "    make dev-stop         Stop all dev containers"
	@echo "    make dev-clean        Stop + remove volumes (fresh start)"
	@echo "    make logs             Tail all container logs"
	@echo "    make ps               Show running containers"
	@echo "    make observability    Add Prometheus + Grafana to running stack"
	@echo ""
	@echo "  ── Build ────────────────────────────────────────────────"
	@echo "    make build-api        Build Rust API Docker image"
	@echo "    make build-worker     Build FFmpeg worker Docker image"
	@echo "    make build-agent      Build media agent Docker image"
	@echo ""
	@echo "  ── Database ─────────────────────────────────────────────"
	@echo "    make migrate          Run pending migrations (local)"
	@echo "    make db-shell         Open psql shell"
	@echo "    make db-reset         Drop + recreate database (destructive)"
	@echo ""
	@echo "  ── Quality ──────────────────────────────────────────────"
	@echo "    make qa-test          Run deep end-to-end QA & A/B testing suite"
	@echo "    make test-api         Run Rust API unit tests"
	@echo "    make test-worker      Run FFmpeg worker unit tests"
	@echo "    make lint-api         Clippy + fmt check"
	@echo ""
	@echo "  ── Production deployment ────────────────────────────────"
	@echo "    make deploy-api           Deploy API to control plane server"
	@echo "    make deploy-media-node    Deploy media agent to a node"
	@echo "    make deploy-worker        Deploy FFmpeg worker to a server"
	@echo ""
	@echo "  ── MVP provisioning (Vultr Mumbai) ──────────────────────"
	@echo "    make provision-worker     Provision a new FFmpeg worker via SSH"
	@echo "    make provision-media-node Provision a new media node via SSH"
	@echo "    make bench-worker         Benchmark FFmpeg copy/transcode capacity"
	@echo "    make bench-media-node     Benchmark MediaMTX stream capacity"
	@echo ""
	@echo "  ── Terraform (infrastructure-as-code) ───────────────────"
	@echo "    make mvp-plan             terraform plan  — Vultr Mumbai MVP env"
	@echo "    make mvp-apply            terraform apply — Vultr Mumbai MVP env"
	@echo ""
	@echo "  See clippingtool-docs/servers/processing/MVP-GUIDE.md for full walkthrough."
	@echo "  See clippingtool-docs/servers/README.md  for all server docs."
	@echo ""

# ── Development ───────────────────────────────────────────────────────────────

# Minimal stack — fastest start, single worker, no observability
# Best for: first-time setup, local feature development, CI
dev-minimal:
	@echo "→ Starting minimal dev stack (API + DB + Redis + MediaMTX + 1 worker)..."
	docker compose -f docker-compose.minimal.yml up -d --build
	@echo ""
	@echo "  API:      http://localhost:8080/health"
	@echo "  RTMP:     rtmp://localhost:1935/live/<stream-key>"
	@echo "  HLS:      http://localhost:8888/live/<stream-key>/index.m3u8"
	@echo "  MTX API:  http://localhost:9997/v3/config/global/get"
	@echo ""
	@echo "  Run 'make smoke-test' to verify everything is working."
	@echo "  See docs/runbooks/RUNBOOK-first-stream.md for full walkthrough."
	@echo ""

# Full stack — separate worker pools + observability-ready
# Best for: testing worker pool behavior, performance benchmarking
dev:
	@echo "→ Starting full local dev stack (3 worker pools)..."
	docker compose up -d --build
	@echo ""
	@echo "  API:        http://localhost:8080"
	@echo "  RTMP:       rtmp://localhost:1935/live/<stream-key>"
	@echo "  HLS:        http://localhost:8888/live/<stream-key>/index.m3u8"
	@echo "  MediaMTX:   http://localhost:9997/v3/config/global/get"
	@echo "  Prometheus: http://localhost:9090  (run 'make observability' first)"
	@echo "  Grafana:    http://localhost:3001  (run 'make observability' first)"
	@echo ""

dev-stop:
	docker compose down
	docker compose -f docker-compose.minimal.yml down

dev-clean:
	docker compose down -v --remove-orphans
	docker compose -f docker-compose.minimal.yml down -v --remove-orphans

observability:
	docker compose --profile observability up -d prometheus grafana
	@echo "  Prometheus: http://localhost:9090"
	@echo "  Grafana:    http://localhost:3001  (admin / admin)"

observability-stop:
	docker compose --profile observability stop prometheus grafana

logs:
	docker compose logs -f --tail=50

logs-api:
	docker compose logs -f --tail=100 api

logs-worker:
	docker compose logs -f --tail=100 worker

ps:
	docker compose ps

# ── Build ──────────────────────────────────────────────────────────────────────

build-api:
	docker build -t clippingtool-api:local ../clippingtool-api/

build-worker:
	docker build -t clippingtool-worker:local ../clippingtool-worker/

build-agent:
	docker build -t clippingtool-media-agent:local ../clippingtool-media-node/agent/

# ── Database ──────────────────────────────────────────────────────────────────

migrate:
	@echo "→ Running migrations via API container..."
	docker compose run --rm api ./clippingtool-api migrate

# Regenerate sqlx offline query cache after adding new sqlx::query! macros.
# Must be run with the local Postgres running (make dev-minimal first).
# The output .sqlx/ files must be committed to git so Docker builds succeed.
sqlx-prepare:
	@echo "→ Regenerating sqlx offline query cache..."
	@echo "  Requires: running Postgres (make dev-minimal) + cargo-sqlx installed"
	@echo "  Run: cargo install sqlx-cli --no-default-features --features postgres"
	@echo ""
	DATABASE_URL=postgres://clippingtool:clippingtool@localhost:5432/clippingtool \
	  cd ../clippingtool-api && cargo sqlx prepare -- --lib
	@echo "✓ .sqlx/ cache updated — commit these files to git"

db-shell:
	docker compose exec postgres psql -U clippingtool -d clippingtool

db-reset:
	@echo "⚠  This will drop and recreate the database. Press Ctrl+C to cancel."
	@sleep 3
	docker compose exec postgres psql -U clippingtool -c "DROP DATABASE IF EXISTS clippingtool;"
	docker compose exec postgres psql -U clippingtool -c "CREATE DATABASE clippingtool;"
	$(MAKE) migrate

# ── Quality ───────────────────────────────────────────────────────────────────

test-api:
	cd ../clippingtool-api && cargo test

test-worker:
	cd ../clippingtool-worker && cargo test

qa-test:
	@echo "→ Running Deep Automated QA & A/B Test Suite (offline)..."
	@bash scripts/qa-suite/run-qa-suite.sh

qa-ab-test:
	@bash scripts/qa-suite/run-qa-suite.sh

# Full live QA + stress test — requires running stack (make dev-minimal first)
qa-live:
	@echo "→ Running full live QA + RTMP stress test..."
	@echo "   Make sure 'make dev-minimal' is running first."
	LIVE_HTTP=true STRESS_STREAMS=5 STRESS_DURATION=60 \
	  bash scripts/qa-suite/run-qa-suite.sh

# Print local pre-production testing guide
local-test:
	@echo ""
	@echo "  ClippingTool — Local Testing Guide"
	@echo "  See: clippingtool-infra/LOCAL-TESTING.md"
	@echo ""
	@echo "  Quick start:"
	@echo "    1. make dev-minimal      — start local stack"
	@echo "    2. make smoke-test       — verify services"
	@echo "    3. make qa-test          — run offline QA suite"
	@echo "    4. make qa-live          — run live stress tests"
	@echo ""
	@echo "  Full walkthrough: cat LOCAL-TESTING.md"
	@echo ""

lint-api:
	cd ../clippingtool-api && cargo clippy -- -D warnings && cargo fmt --check

lint-all:
	$(MAKE) lint-api
	cd ../clippingtool-worker && cargo clippy -- -D warnings
	cd ../clippingtool-media-node/agent && cargo clippy -- -D warnings

# ── Deployment ────────────────────────────────────────────────────────────────
# Set these env vars before deploying:
#   DEPLOY_HOST_API      = IP/hostname of API server
#   DEPLOY_HOST_MEDIA    = IP/hostname of media node
#   DEPLOY_HOST_WORKER   = IP/hostname of worker server
#   DEPLOY_USER          = SSH user (default: deploy)
#   VERSION              = Docker image tag to deploy (default: latest)

DEPLOY_USER  ?= deploy
VERSION      ?= latest

deploy-api:
	@echo "→ Deploying API ($(VERSION)) to $(DEPLOY_HOST_API)..."
	ssh $(DEPLOY_USER)@$(DEPLOY_HOST_API) "mkdir -p /opt/clippingtool"
	scp servers/control-plane/docker-compose.yml \
	    servers/control-plane/.env \
	    $(DEPLOY_USER)@$(DEPLOY_HOST_API):/opt/clippingtool/
	ssh $(DEPLOY_USER)@$(DEPLOY_HOST_API) "cd /opt/clippingtool && VERSION=$(VERSION) docker compose pull && docker compose up -d"
	@echo "✓ API deployed"

deploy-media-node:
	@echo "→ Deploying media agent ($(VERSION)) to $(DEPLOY_HOST_MEDIA)..."
	ssh $(DEPLOY_USER)@$(DEPLOY_HOST_MEDIA) "mkdir -p /opt/clippingtool"
	scp servers/media-node/docker-compose.yml \
	    servers/media-node/.env \
	    mediamtx-dev.yml \
	    $(DEPLOY_USER)@$(DEPLOY_HOST_MEDIA):/opt/clippingtool/
	ssh $(DEPLOY_USER)@$(DEPLOY_HOST_MEDIA) "cd /opt/clippingtool && cp mediamtx-dev.yml mediamtx.yml && VERSION=$(VERSION) docker compose pull && docker compose up -d"
	@echo "✓ Media node deployed"

deploy-worker:
	@echo "→ Deploying worker ($(VERSION)) to $(DEPLOY_HOST_WORKER)..."
	ssh $(DEPLOY_USER)@$(DEPLOY_HOST_WORKER) "mkdir -p /opt/clippingtool"
	scp servers/worker/docker-compose.yml \
	    servers/worker/.env \
	    $(DEPLOY_USER)@$(DEPLOY_HOST_WORKER):/opt/clippingtool/
	ssh $(DEPLOY_USER)@$(DEPLOY_HOST_WORKER) "cd /opt/clippingtool && VERSION=$(VERSION) docker compose pull && docker compose up -d"
	@echo "✓ Worker deployed"

# ── MVP Provisioning ──────────────────────────────────────────────────────────
# Set PROVISION_HOST before running:
#   export PROVISION_HOST=<server-ip>
#   export PROVISION_USER=root       (default for new Vultr instances)
#
# The scripts install Docker, configure firewall, deploy the service,
# and print the next steps.

PROVISION_USER ?= root

provision-worker:
	@test -n "$(PROVISION_HOST)" || (echo "✗ PROVISION_HOST is not set. export PROVISION_HOST=<ip>"; exit 1)
	@echo "→ Provisioning FFmpeg worker on $(PROVISION_HOST)..."
	@echo "  This installs Docker, configures the firewall, and starts the worker."
	@echo ""
	bash scripts/provision-worker.sh $(PROVISION_HOST) $(PROVISION_USER)

provision-media-node:
	@test -n "$(PROVISION_HOST)" || (echo "✗ PROVISION_HOST is not set. export PROVISION_HOST=<ip>"; exit 1)
	@echo "→ Provisioning media node on $(PROVISION_HOST)..."
	@echo "  This installs Docker + MediaMTX, configures NVMe, and starts the agent."
	@echo ""
	bash scripts/provision-media-node.sh $(PROVISION_HOST) $(PROVISION_USER)

# ── Benchmarking ──────────────────────────────────────────────────────────────
# Measure actual FFmpeg and MediaMTX capacity before setting CAPACITY_STREAMS
# or MAX_CONCURRENCY. Run benchmarks on the real production hardware.

bench-worker:
	@test -n "$(PROVISION_HOST)" || (echo "✗ PROVISION_HOST is not set. export PROVISION_HOST=<ip>"; exit 1)
	@echo "→ Running FFmpeg benchmark on $(PROVISION_HOST)..."
	@echo "  Tests: stream-copy throughput, 1080p transcode concurrency, thumbnail speed."
	@echo ""
	bash scripts/benchmark-worker.sh $(PROVISION_HOST) $(PROVISION_USER)

bench-media-node:
	@test -n "$(PROVISION_HOST)" || (echo "✗ PROVISION_HOST is not set. export PROVISION_HOST=<ip>"; exit 1)
	@echo "→ Running MediaMTX benchmark on $(PROVISION_HOST)..."
	@echo "  Tests: concurrent stream ingest, NVMe write throughput, recording overhead."
	@echo ""
	bash scripts/benchmark-media-node.sh $(PROVISION_HOST) $(PROVISION_USER)

# ── Terraform ─────────────────────────────────────────────────────────────────
# MVP environment: 1 Vultr Mumbai media node + 1 Vultr Mumbai worker.
# Copy terraform/environments/mvp-vultr/terraform.tfvars.example
# to terraform/environments/mvp-vultr/terraform.tfvars and fill in your keys.

MVP_TF_DIR = terraform/environments/mvp-vultr

mvp-plan:
	@echo "→ terraform plan — MVP Vultr Mumbai environment"
	@echo "  Ensure terraform.tfvars exists (copy from terraform.tfvars.example)."
	@echo ""
	cd $(MVP_TF_DIR) && terraform init -input=false && terraform plan -input=false

mvp-apply:
	@echo "→ terraform apply — MVP Vultr Mumbai environment"
	@echo "⚠  This will create real infrastructure and incur costs."
	@echo "   Press Ctrl+C within 5 seconds to cancel."
	@sleep 5
	cd $(MVP_TF_DIR) && terraform init -input=false && terraform apply -input=false

# ── Utilities ─────────────────────────────────────────────────────────────────

# Human-readable status of all running services
# Works for both dev and dev-minimal stacks
status:
	@echo ""
	@echo "  ── Service health ──────────────────────────────────────"
	@curl -sf http://localhost:8080/health > /dev/null \
	  && echo "  API              ✓  http://localhost:8080/health" \
	  || echo "  API              ✗  (not responding)"
	@curl -sf http://localhost:9997/v3/config/global/get > /dev/null \
	  && echo "  MediaMTX         ✓  http://localhost:9997" \
	  || echo "  MediaMTX         ✗  (not responding)"
	@(docker compose exec -T redis redis-cli --no-auth-warning -a devpassword ping 2>/dev/null \
	  || docker compose -f docker-compose.minimal.yml exec -T redis redis-cli --no-auth-warning -a devpassword ping 2>/dev/null) \
	  | grep -q PONG && echo "  Redis            ✓" || echo "  Redis            ✗"
	@(docker compose exec -T postgres pg_isready -U clippingtool 2>/dev/null \
	  || docker compose -f docker-compose.minimal.yml exec -T postgres pg_isready -U clippingtool 2>/dev/null) \
	  | grep -q "accepting" && echo "  PostgreSQL       ✓" || echo "  PostgreSQL       ✗"
	@echo ""
	@echo "  ── Media nodes registered ──────────────────────────────"
	@curl -s http://localhost:8080/v1/media-nodes \
	  -H "Authorization: Bearer dev-bypass-token" 2>/dev/null \
	  | grep -o '"name":"[^"]*"' | sed 's/"name":"//;s/"//' \
	  | while read n; do echo "  $$n"; done || echo "  (none — API not ready or no nodes)"
	@echo ""

# Smoke test — verify the core loop is working without pushing a real stream
# Requires dev-minimal or dev to be running
smoke-test:
	@echo ""
	@echo "  ── ClippingTool smoke test ──────────────────────────────"
	@echo ""
	@echo "  1. API health..."
	@curl -sf http://localhost:8080/health > /dev/null \
	  && echo "     ✓ API responding" || (echo "     ✗ API not responding — run 'make dev-minimal' first" && exit 1)
	@echo ""
	@echo "  2. MediaMTX health..."
	@curl -sf http://localhost:9997/v3/config/global/get > /dev/null \
	  && echo "     ✓ MediaMTX responding" || echo "     ✗ MediaMTX not responding"
	@echo ""
	@echo "  3. Registered media nodes..."
	@NODES=$$(curl -s http://localhost:8080/v1/media-nodes \
	  -H "Authorization: Bearer dev-bypass-token" 2>/dev/null | grep -c '"id"' || echo 0); \
	  [ "$$NODES" -gt 0 ] \
	  && echo "     ✓ $$NODES node(s) registered" \
	  || echo "     ✗ No media nodes registered (agent may still be starting)"
	@echo ""
	@echo "  4. Redis queue connectivity..."
	@(docker compose exec -T redis redis-cli --no-auth-warning -a devpassword ping 2>/dev/null \
	  || docker compose -f docker-compose.minimal.yml exec -T redis redis-cli --no-auth-warning -a devpassword ping 2>/dev/null) \
	  | grep -q PONG && echo "     ✓ Redis responding" || echo "     ✗ Redis not responding"
	@echo ""
	@echo "  ── Smoke test complete ──────────────────────────────────"
	@echo "  For the full first-stream walkthrough:"
	@echo "  see docs/runbooks/RUNBOOK-first-stream.md"
	@echo ""

redis-cli:
	docker compose exec redis redis-cli --no-auth-warning -a devpassword 2>/dev/null \
	  || docker compose -f docker-compose.minimal.yml exec redis redis-cli --no-auth-warning -a devpassword

# Inspect Redis queues
queue-stats:
	@echo "=== Queue depths ==="
	@(docker compose exec -T redis redis-cli --no-auth-warning -a devpassword \
	  || docker compose -f docker-compose.minimal.yml exec -T redis redis-cli --no-auth-warning -a devpassword) \
	  LLEN ct:queue:clip-copy-high \
	  LLEN ct:queue:clip-copy-normal \
	  LLEN ct:queue:clip-copy-low \
	  LLEN ct:queue:clip-transcode \
	  LLEN ct:queue:thumbnail \
	  LLEN ct:queue:dead-letter 2>/dev/null || echo "(Redis not running)"

# Health check all services — alias for status
health: status

# Production health check (requires DEPLOY_HOST_API to be set)
health-production:
	@echo "=== Production health ==="
	@curl -sf https://api.clippingtool.com/health && echo "  API: ✓" || echo "  API: ✗"

# Migrate production database (Supabase)
migrate-production:
	@echo "→ Running migrations against production Supabase..."
	@echo "  Make sure DATABASE_URL points to production Supabase (port 5432)."
	cd ../clippingtool-api && cargo sqlx migrate run
