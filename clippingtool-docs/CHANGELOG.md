# ClippingTool — Engineering Changelog

All notable changes to the polyrepo. Each entry lists the affected repo,
the category (BUG / GAP / FEAT / REFACTOR / SECURITY / INFRA / DOCS), and the exact file.

Format: `[REPO] CATEGORY — description (file)`

---

## Session 8 — Newsroom Playout Adaptation, Automated Edge Failover, Redis HA & Distributed Tracing

### clippingtool-api

- **[API] FEAT** — Bumped `MAX_CLIP_DURATION_SECS` from 7,200 (2h) to 14,400 (4h) across `service.rs`, `validation.rs`, and unit test fixtures to support live marathon news broadcasts.
  `src/clips/service.rs`, `src/validation.rs`
- **[API] FEAT** — Added `get_redis_conn_with_retry` and `enqueue_job_with_retry` with exponential backoff on `AppState` to prevent 500 errors during Redis failovers.
  `src/infrastructure/state.rs`
- **[API] FEAT** — Upgraded `HeartbeatMonitor` to automatically migrate broadcast streams on stale edge nodes to `backup_media_node_id` or lowest-loaded active node. Emits `StreamFailoverTriggered`.
  `src/media_orchestrator/reconciliation/heartbeat_monitor.rs`
- **[API] FEAT** — Added Case 3b in `Reconciler` to provision stream path on target failover node when `actual_state == 'recovering'`.
  `src/media_orchestrator/reconciliation/reconciler.rs`
- **[API] FEAT** — Injected unique W3C `trace_id` (`ct-<uuid>`) during clip job enqueue.
  `src/clips/handlers.rs`

### clippingtool-worker

- **[WORKER] FEAT** — Added `trace_id: Option<String>` to `JobEnvelope`.
  `src/jobs/types.rs`
- **[WORKER] FEAT** — Instrumented `process_job` with `queue_dwell_ms`, `duration_ms`, and `total_turnaround_ms` latency metrics correlated by `trace_id`.
  `src/jobs/processor.rs`
- **[WORKER] RESILIENCE** — Added persistent connection retry loop in `handle_failed_job` preventing dropped jobs during Redis restarts.
  `src/queues/mod.rs`

### clippingtool-web

- **[WEB] FEAT** — Newsroom-optimized live cutting console in `LiveCutter.svelte`:
  - 2-tier quick preset grid: Soundbites (`30s`, `1m`, `2m`, `5m`) vs Broadcast Shows (`10m`, `15m`, `30m`, `1h`).
  - Broadcast Schedule & Wall-Clock Timecode Range Picker (`Start HH:MM:SS` to `End HH:MM:SS`) with rundown helpers (`-15m Block`, `-30m Bulletin`, `-1h Program`).
  - News Editorial Tags (`#BreakingNews`, `#LiveReport`, `#Exclusive`, `#SpecialReport`, `#Debate`, `#Headlines`).
  - Multi-hour DVR rolling buffer scrub scale (`30m`, `1h`, `2h`, `4h`).
  `src/lib/components/editor/LiveCutter.svelte`
- **[WEB] CONFIG** — Swapped stale Cloudflare tunnel URLs to `http://localhost:8080`, `http://localhost:8888`, and `http://localhost:8889` in `.env.local`.
  `.env.local`

### clippingtool-infra

- **[INFRA] PERF** — Enforced strict `mem_limit` across all 9 containers in `docker-compose.yml`. Stack idle footprint reduced to ~110–130 MB active RAM.
  `docker-compose.yml`
- **[INFRA] TEST** — Updated QA test suite 4.4 for 4-hour clip boundary; 81 / 81 tests passing.
  `scripts/qa-suite/run-qa-suite.ps1`

### clippingtool-docs

- **[DOCS] ARCH** — Created `ADR-021: Hybrid Architecture & Automated Edge Failover for 24/7 News Channels`.
  `clippingtool-docs/adr/ADR-021-hybrid-architecture-and-automated-failover.md`
- **[DOCS] ARCH** — Created `ADR-022: Zero-Downtime Maintenance and Rolling Upgrades for 24/7 Broadcast Channels`.
  `clippingtool-docs/adr/ADR-022-zero-downtime-maintenance-and-rolling-upgrades.md`
- **[DOCS] RUNBOOK** — Updated `RUNBOOK-drain-media-node.md` with 24/7 news dual-output failover and restream re-routing procedures.
  `clippingtool-docs/runbooks/RUNBOOK-drain-media-node.md`

---

## Session 7 — Realtime Stream WebRTC Port & Dynamic Restream Engine

### clippingtool-infra

- **[INFRA] BUG** — `docker-compose.yml` & `docker-compose.minimal.yml` mapped port 8889 only as TCP. MediaMTX requires UDP for WebRTC media packets. Added `"8889:8889/udp"`. Unblocks browser WebRTC video frames.
  `clippingtool-infra/docker-compose.yml`, `clippingtool-infra/docker-compose.minimal.yml`

### clippingtool-web

- **[WEB] BUG** — `LivePlayer.svelte` was prematurely entering `webrtc` mode upon SDP exchange before ICE verification. When UDP was blocked or unroutable, player stayed on a black screen. Added 3s ICE connection verification and `oniceconnectionstatechange` handler to fall back automatically to Low-Latency HLS (`:8888`).
  `src/lib/components/player/LivePlayer.svelte`

- **[WEB] BUG** — `dashboard/+page.svelte` had redundant type narrowing check on `activeStream?.status` causing TypeScript check failure. Fixed else clause.
  `src/routes/(app)/dashboard/+page.svelte`

### clippingtool-api

- **[API] BUG** — `media_nodes/handlers.rs` `trigger_restream`:
  - Fixed query failing to resolve `api_base_url` when `active_media_node_id` was NULL. Added active node fallback.
  - Added URL-encoding (`live%2F{stream_key}`) for MediaMTX REST API router.
  - Added `POST /v3/config/paths/add` fallback when path not yet present in MediaMTX configuration.
  - Exported `pub(crate) async fn trigger_restream`.
  `src/media_nodes/handlers.rs`

- **[API] BUG** — `media_nodes/handlers.rs` `stream_started_handler` now assigns `active_media_node_id` on stream when publisher connects.
  `src/media_nodes/handlers.rs`

- **[API] BUG** — `dev/handlers.rs` `bootstrap_local_test` now populates `active_media_node_id` on test stream.
  `src/dev/handlers.rs`

- **[API] FEAT** — `streams/handlers.rs`: Linking or unlinking destinations on an active live stream now dynamically invokes `trigger_restream` to update MediaMTX forwarding immediately.
  `src/streams/handlers.rs`

---

## Session 6 — Full Frontend Wiring, Publishing Pipeline, Worker Executor

### clippingtool-web

- **[WEB] BUG** — `settings/+page.svelte` had 3 stale "Clerk" references. Fixed to "Supabase managed"
  and "Supabase Auth" throughout the Authentication section.
  `src/routes/(app)/settings/+page.svelte`

- **[WEB] FEAT** — `destinations/+page.svelte` fully rewritten. Now wired to `destinationsApi`
  (org-scoped URL, correct platform types). Added:
  - Full **Create modal** with platform picker (YouTube/Facebook/Twitch/Custom RTMP), RTMP URL,
    stream key (password input), security notice (AES-256-GCM encrypted at rest, never returned)
  - Full **Edit modal** (name-only; rotation hint for credentials)
  - **Delete** button with browser `confirm()` guard (soft-delete via API)
  - Dev mock fallback with correct `DestinationPlatform` values (`rtmp_custom` not `rtmp`)
  `src/routes/(app)/destinations/+page.svelte`

- **[WEB] BUG** — `assets/+page.svelte` rewired from stale `get_('/v1/assets')` to
  `assetsApi.list(orgId)`. Fixed table columns: `filename`→`name`, `content_type`→`mime_type`,
  `status` removed (Asset type has no status — use `type` field). Upload URL now org-scoped.
  `src/routes/(app)/assets/+page.svelte`

- **[WEB] FEAT** — `publishing/+page.svelte` fully rewritten. Now wired to `publishingApi`.
  Added:
  - **Publish Clip modal**: loads ready clips + active destinations via `Promise.all`, clip picker,
    destination picker, optional `datetime-local` schedule, security/async info notice
  - Status polling: `setInterval(5000)` auto-refreshes while any job is `running/queued/pending`
  - "Auto-refreshing" live badge in table header
  - Error message column when job has failed
  - Correct `queued` status handling (was missing from old page)
  - `onDestroy` cleanup for poll timer
  `src/routes/(app)/publishing/+page.svelte`

- **[WEB] FEAT** — New `src/lib/api/publishing.ts` client:
  - `publishingApi.list(orgId)` — paginated, org-scoped
  - `publishingApi.create(req)` — POST /v1/publishing
  - `publishingApi.get(jobId)` — GET /v1/publishing/:id
  `src/lib/api/publishing.ts`

- **[WEB] BUG** — `+layout.svelte` sidebar hardcoded `2` live channel badge.
  Replaced with dynamic `liveCount` store (fetches `/v1/streams?organization_id=...`,
  counts `status === 'live'`). Badge hidden when count is 0. Refreshes on org change.
  Dev bypass mode sets mock count of 2 so UI renders correctly without API.
  `src/routes/(app)/+layout.svelte`

### clippingtool-api

- **[API] FEAT** — `publishing/handlers.rs` — completed the **publishing pipeline** end-to-end:
  - `create_handler` now enqueues a Redis job to `ct:queue:publishing` (LPUSH) after DB insert.
    Job payload includes `publishing_job_id`, `organization_id`, `clip_id`, `destination_id`.
  - New `internal_router()` mounts worker-facing endpoints under `/v1/internal/publishing/`:
    - `GET /:id/exec-context` — worker fetches clip presigned R2 URL + decrypted RTMP credentials.
      Marks job `running`. Protected by `WORKER_API_TOKEN` bearer auth (not Supabase JWT).
    - `PATCH /:id` — worker reports `running`/`completed`/`failed` + optional error message.
      Protected by `WORKER_API_TOKEN` bearer auth.
  `src/publishing/handlers.rs`

- **[API] FEAT** — `infrastructure/router.rs` — internal routes separated from user-protected
  routes. `/v1/internal/*` routes are NOT wrapped by the Supabase JWT auth middleware.
  They use their own `WORKER_API_TOKEN` validation inline.
  `src/infrastructure/router.rs`

- **[API] FEAT** — `errors.rs` — added `AppError::BadRequest(String)` variant → HTTP 400.
  `src/errors.rs`

- **[API] FEAT** — `config.rs` — added `worker_api_token: String` field.
  Loaded from `WORKER_API_TOKEN` env var.
  Dev default: `"dev-worker-token-insecure"` (startup panics in production if unset).
  `src/config.rs`

- **[API] FEAT** — `queue_snapshot.rs` — added `("publishing", &["ct:queue:publishing"])` to
  `POOL_QUEUES` table so the metrics endpoint includes publishing queue depth.
  `src/queue_snapshot.rs`

### clippingtool-worker

- **[WORKER] FEAT** — New `ffmpeg/publishing.rs` module — **RTMP publishing executor**:
  - `PublishingPayload` struct (job_id, org_id, clip_id, destination_id)
  - `run_publishing()`: fetches exec context from API → marks running → runs FFmpeg RTMP push
    → reports completed/failed to API
  - Stream copy (`-c copy -f flv`) — no re-encode, fastest path
  - `-re` flag for realtime push speed
  - 30s network timeout (`-rw_timeout 30000000`)
  - Credentials held in memory only for the FFmpeg process duration; never logged
  - Credential-safe logging: RTMP URL logged without stream key (`*` redacted)
  `src/ffmpeg/publishing.rs`

- **[WORKER] FEAT** — `ffmpeg/mod.rs` — registered `pub mod publishing`.
  `src/ffmpeg/mod.rs`

- **[WORKER] FEAT** — `jobs/types.rs` — added `PUBLISHING = "ct:queue:publishing"` queue constant.
  Added `PUBLISHING` to `ALL` queue list.
  `src/jobs/types.rs`

- **[WORKER] FEAT** — `jobs/processor.rs` — added `"publishing"` job type dispatch to
  `run_publishing(payload, &cfg)`. Imports `PublishingPayload`.
  `src/jobs/processor.rs`

- **[WORKER] FEAT** — `config.rs` — added `WorkerPoolType::Publishing` and `WorkerPoolType::All`
  variants. `Publishing` consumes `[ct:queue:publishing]`. `All` consumes `ALL` queues
  (MVP single-worker mode, `WORKER_POOL_TYPE=all`). Default concurrency: Publishing=4, All=4.
  `src/config.rs`

---

## Session 5 — Deep End-to-End Audit & Fixes

### clippingtool-api

- **[API] BUG** — `media_orchestrator/mod.rs` `create_stream` UPDATE statement omitted `srt_ingest_url` column.
  Migration 013 added the column and `rotate_key_handler` wrote to it, but initial stream creation left it NULL.
  Clients that lost the creation response could never recover their SRT URL. Fixed by adding `srt_ingest_url = $5`
  to the UPDATE and passing `created.srt_ingest_url` as parameter `$5`.
  `src/media_orchestrator/mod.rs`

- **[API] BUG** — `queue_snapshot.rs` `POOL_QUEUES` entry for `"export"` pool listed
  `["ct:queue:clip-copy-high", "ct:queue:clip-transcode"]` — wrong. Worker's `WorkerPoolType::Export`
  consumes `[CLIP_TRANSCODE, CLIP_COPY_LOW]`. Fixed to `["ct:queue:clip-transcode", "ct:queue:clip-copy-low"]`.
  Affects metrics/autoscaler display only (not actual routing).
  `src/queue_snapshot.rs`

- **[API] FEAT** — `clips/handlers.rs` added `QUEUE_CLIP_COPY_LOW` constant (was defined in worker but never in API).
  Clarified LPUSH+BLPOP is LIFO (not FIFO as the old comment claimed) — intentional for interactive clip recency.
  Improved priority label in job body to `"transcode"/"high"/"normal"`.
  Added `needs_transcode` to DB insert CASE expression.
  `src/clips/handlers.rs`

- **[API] SECURITY** — `destinations/handlers.rs` credentials were stored plaintext despite column being named
  `stream_key_encrypted`. Implemented AES-256-GCM encryption at rest:
  - New `src/crypto/mod.rs` module: `encrypt_credential()` / `decrypt_credential()` with nonce-prepended
    base64 output, full test suite (round-trip, nonce freshness, wrong-key rejection, tamper detection)
  - `destinations/handlers.rs` now encrypts `rtmp_url` and `stream_key_secret` before INSERT
  - New `POST /v1/destinations/:id/credentials` endpoint for credential rotation (admin only)
  - Added `decrypt_destination_credential()` for internal publishing job use
  - Added `aes-gcm = "0.10"` to `Cargo.toml`
  `src/crypto/mod.rs`, `src/destinations/handlers.rs`, `Cargo.toml`

- **[API] FEAT** — `config.rs` added `credential_encryption_key: [u8; 32]` field.
  Loaded from `CREDENTIAL_ENCRYPTION_KEY` env var (base64-encoded 32 bytes).
  Dev: falls back to a fixed default key with a warning (NEVER in production).
  Production release build: startup fails if env var is not set.
  `src/config.rs`

- **[API] BUG** — `clips/service.rs` R2 client used `force_path_style(false)`. R2 SDK presigning requires
  `force_path_style(true)` (path-style) for correct URL generation. Fixed to match worker.
  `src/clips/service.rs`

- **[API] BUG** — `assets/handlers.rs` R2 presigned PUT URL generation also used `force_path_style(false)`.
  Fixed to `force_path_style(true)` for consistency with worker and clips service.
  `src/assets/handlers.rs`

- **[API] AUDIT] — `publishing/handlers.rs` audited. PRD PUB-001/PUB-002 compliant:
  list/create/get handlers correct, membership check correct, role check (Publisher+) correct.
  No issues found. ✅

- **[API] AUDIT] — `auth/webhook.rs` audited. Returns 410 Gone with correct JSON body.
  Tombstone function compiles correctly. ✅

### clippingtool-worker

- **[WORKER] BUG** — `lifecycle/mod.rs` `drain_consumers()` used an unconditional `tokio::time::sleep(60s)`.
  Replaced with a poll-loop (250ms interval) that checks `ConsumerHandle::is_shutdown_confirmed()`.
  Added `DRAIN_TIMEOUT_SECS = 120` constant — process exits after 120s even if jobs are still running
  (they will be re-queued via dead-letter). Drain timeout doubled from 60s to 120s for safety.
  `src/lifecycle/mod.rs`

- **[WORKER] FEAT** — `queues/mod.rs` `ConsumerHandle` gains `shutdown_confirmed: Arc<AtomicBool>` field
  and `is_shutdown_confirmed()` method. `run_consumer` sets the flag after `acquire_many()` returns
  (i.e. after all in-flight jobs finish). `spawn_consumer_task` wires the clone through.
  `src/queues/mod.rs`

### clippingtool-web

- **[WEB] BUG** — `channels/+page.svelte` rewired to use real `streamsApi` (from `$lib/api/streams`).
  Removed mock data fallback. Added:
  - One-time stream-key reveal modal (shown only at stream creation, never again)
  - SRT ingest URL display panel
  - Rotate Key button (POST /v1/streams/:id/rotate-key)
  - Delete button with confirmation
  - Proper `displayState()` mapping from backend `actual_state` to UI labels
  - `currentOrgId` store reactive reload
  `src/routes/(app)/channels/+page.svelte`

- **[WEB] BUG** — `clips/+page.svelte` rewired to use `clipsApi.list(orgId)` (from `$lib/api/clips`).
  Removed stale `get_('/v1/clips')` call (missing `organization_id` param). Mock data retained as
  graceful dev fallback only. Added `currentOrgId` reactive reload.
  `src/routes/(app)/clips/+page.svelte`

- **[WEB] AUDIT** — `stores/auth.ts` audited. Fully Supabase-backed (`onAuthStateChange` driven).
  Dev bypass guard correct (`import.meta.env.DEV && VITE_DEV_AUTH_BYPASS`). No stale Clerk references. ✅

---

## Session 4 — 2025

### clippingtool-media-node

- **[MEDIA-NODE] BUG** — Added `srt_port: u16` field to `Config` struct; reads `SRT_PORT` env var (default 8890).
  `agent/src/config.rs`

- **[MEDIA-NODE] BUG** — Heartbeat payload now includes `rtmp_port`, `hls_port`, `srt_port` so the control plane DB
  stays in sync with the node's actual port configuration without manual updates.
  `agent/src/heartbeat.rs`

- **[MEDIA-NODE] GAP** — Production mediamtx.yml.template:
  - Added SRT stanza (`srt: true`, `srtAddress: :${MEDIAMTX_SRT_PORT}`)
  - Added `${MEDIAMTX_SRT_PORT}` to variable list
  - Added `${NODE_ID}` to variable list
  - Fixed `pathDefaults.runOnReady` / `runOnNotReady` JSON escaping (was using single-quoted JSON which breaks curl)
  - Added `recordFormat: mpegts` to `pathDefaults` (per-path override ensures no fmp4 even if global default changes)
  `config/mediamtx.yml.template`

- **[MEDIA-NODE] BUG** — Added `serde` feature to `uuid` crate in `Cargo.toml`; fixes compile error
  `E0277: Uuid does not implement Serialize` in `segment_reporter.rs`.
  `agent/Cargo.toml`

### clippingtool-api

- **[API] BUG** — `antmedia/mod.rs` `CreatedStream` initializer used old field names `ingest_url` / `playback_url`.
  Fixed to `rtmp_ingest_url`, `srt_ingest_url: None`, `hls_playback_url`.
  `src/media_orchestrator/providers/antmedia/mod.rs`

- **[API] BUG** — Stream quota check counted `desired_state = 'live'` instead of
  `actual_state NOT IN ('stopped', 'failed')`. A crashed stream leaked quota indefinitely.
  `src/streams/handlers.rs`

- **[API] BUG** — `check_node_health` query missing `srt_port` column and `ProviderConfig` missing `srt_port` field.
  Fixed both; health check now uses the node's actual SRT port from DB, not a hardcoded constant.
  `src/media_orchestrator/mod.rs`

- **[API] BUG** — `CandidateNode` struct missing `srt_port: Option<i32>` field. Caused compile error when
  `mod.rs` tried to read `candidate.srt_port`. Fixed across all structs and query projection.
  `src/media_orchestrator/placement/scheduler.rs`

- **[API] BUG** — `reconciler.rs` line 258: `node_id.unwrap_or(Uuid::nil())` called on `Uuid` (not `Option<Uuid>`).
  `node_id` is already destructured from `Some(node_id)` at line 229.
  `src/media_orchestrator/reconciliation/reconciler.rs`

- **[API] BUG** — `heartbeat_handler` in `media_nodes/handlers.rs` did not accept `rtmp_port`, `hls_port`, `srt_port`
  from the agent. Updated `HeartbeatBody` + SQL UPDATE to include all three ports via `COALESCE`.
  `src/media_nodes/handlers.rs`

- **[API] FEAT** — `clips/service.rs` `resolve_segments()`:
  - Added `cfg: &Config` parameter
  - Archived segments (status='archived') now generate presigned R2 GET URLs (15-min TTL)
  - NVMe-local segments pass through as absolute paths (no change)
  - Added `build_r2_client()` and `generate_r2_presigned_get_url()` helper functions
  - Added `R2_PRESIGNED_TTL_SECS = 900` constant
  - Updated all three call sites in `clips/handlers.rs` to pass `&state.config`
  `src/clips/service.rs`, `src/clips/handlers.rs`

### Migrations

- **[INFRA] FEAT** — Migration 014: `enable_recording` column on `streams`, `hls_port` on `media_nodes`,
  `hostname` on `media_nodes`. All referenced in `rotate_key_handler` query.
  `clippingtool-api/migrations/014_enable_recording.sql`

### clippingtool-web

- **[WEB] BUG** — `streams.ts` API client used stale org-scoped URL patterns
  (`/v1/organizations/${orgId}/streams`) instead of flat patterns matching the Rust router
  (`/v1/streams?organization_id=...`). Full rewrite with correct URLs, SRT field types,
  stream lifecycle states, rotate-key, start/stop methods.
  `src/lib/api/streams.ts`

- **[WEB] BUG** — `clips.ts` API client used stale URL patterns and wrong type definitions
  (`draft` status, `source_recording_id` field). Full rewrite matching the backend's
  5-mode clip architecture (range/last-n/markers/export), correct field names,
  optimistic locking version field.
  `src/lib/api/clips.ts`

- **[WEB] BUG** — `destinations.ts` API client used stale org-scoped URL pattern
  (`/v1/organizations/${orgId}/destinations`) and wrong field name (`type` → `platform`).
  Full rewrite with correct paths, paginated response type, update method added.
  `src/lib/api/destinations.ts`

---

## Session 3 — RTMP/SRT Audit

### clippingtool-api

- **[API] BUG-1 CRITICAL** — `delete_stream` / `DeleteStreamCommand` carried `stream_id` UUID as the MediaMTX path.
  MediaMTX paths are `live/<stream_key>`, not UUIDs. Added `stream_key` field to `DeleteStreamCommand`;
  all callers updated.
  `src/media_orchestrator/providers/mod.rs`, `src/streams/handlers.rs`, `src/media_orchestrator/mod.rs`,
  `src/media_orchestrator/reconciliation/reconciler.rs`

- **[API] BUG-2 CRITICAL** — `get_stream_status(stream_id)` cannot reconstruct the MediaMTX path
  (`live/<stream_key>`) from a UUID alone. Reconciler now uses `list_active_streams()` and matches
  by `path_name == "live/<stream_key>"`.
  `src/media_orchestrator/reconciliation/reconciler.rs`

- **[API] BUG-3 CRITICAL** — `rotate_key_handler` only updated the DB with the new key but never told MediaMTX.
  Full rewrite: register new path first → delete old path → atomic DB update.
  `src/streams/handlers.rs`

- **[API] BUG-4** — `hls_playback_url()` built URL without `live/` prefix. MediaMTX serves HLS at
  `/<path_name>/index.m3u8` where `path_name = live/<stream_key>`.
  `src/media_orchestrator/providers/mod.rs`

- **[API] BUG-5** — SRT capability advertised by `MediaCapabilities` but no SRT URL was ever built.
  Added `srt_port` to `ProviderConfig`, `srt_ingest_url()` method, `srt_ingest_url` to `CreatedStream`,
  migration 013 adds `srt_port` to `media_nodes` and `srt_ingest_url` to `streams`.
  `src/media_orchestrator/providers/mod.rs`, `migrations/013_srt_support.sql`

- **[API] BUG-6** — `runOnPublish` in MediaMTX path config used `$MEDIAMTX_PATH` inside a Rust format string
  (would be interpolated before reaching MediaMTX). Fixed to literal `live/{stream_key}`.
  `src/media_orchestrator/providers/mediamtx/mod.rs`

- **[API] BUG-7** — `recordFormat: "fmp4"` in MediaMTX path config. fmp4 segments cannot be concatenated
  with `-c copy` due to init segment dependency. Fixed to `"mpegts"` everywhere.
  `src/media_orchestrator/providers/mediamtx/mod.rs`, `clippingtool-infra/mediamtx-dev.yml`

### clippingtool-infra

- **[INFRA] GAP-1** — No SRT stanza in `mediamtx-dev.yml`. Added `srt: true`, `srtAddress: :8890`.
  `mediamtx-dev.yml`, `docker-compose.yml`, `docker-compose.minimal.yml`

- **[INFRA] GAP-2** — `provision-media-node.sh` did not open UFW 8890/udp or add SRT stanza to MediaMTX config.
  Fixed: UFW rule added, SRT stanza injected, `recordFormat: mpegts` enforced in generated config.
  `scripts/provision-media-node.sh`

---

## Session 2 — Documentation + Infrastructure

### clippingtool-docs

- **[DOCS] FEAT** — `PRODUCTION-ARCHITECTURE.md` — full 34-section architecture document
- **[DOCS] FEAT** — `DEVELOPER-SETUP.md` — cargo sqlx prepare workflow, local dev setup
- **[DOCS] FEAT** — 24 server documentation files in `servers/`
- **[DOCS] FEAT** — `servers/DVR-STRATEGY.md` — 3-tier DVR storage model
- **[DOCS] FEAT** — `servers/MVP-GUIDE.md` — Vultr Mumbai MVP deployment guide
- **[DOCS] FEAT** — 10 security documents (BREACH_RUNBOOK, SECRET-SCANNING, ASSET-INVENTORY)

### clippingtool-infra

- **[INFRA] FEAT** — All Makefile targets implemented (`provision-worker`, `provision-media-node`, `bench-*`,
  `mvp-plan`, `mvp-apply`)
- **[INFRA] FEAT** — Vultr Mumbai MVP spec integrated throughout all infra files
- **[INFRA] FEAT** — `terraform/environments/mvp-vultr/` — complete MVP Terraform config
- **[INFRA] FEAT** — `terraform/providers/vultr/` — Vultr provider module

### clippingtool-api + worker

- **[API] BUG** — `redis = "0.24"` pinned in both Cargo.toml files (TLS connection bug in 0.25+)
- **[API] BUG** — 12 compile errors fixed
- **[API]** — `cargo check` clean (sqlx offline errors only, as expected without DB)

---

## Session 1 — Initial Scaffold + Audit

### All repos

- **[ALL] FEAT** — Full inventory and deep audit of all 7 repos
- **[ALL] BUG** — Deleted 7 dead files (stale, unreachable, contradicting architecture)
- **[ALL] BUG** — Fixed 8 compile errors (BUG-1 through BUG-8)
- **[ALL] REFACTOR** — 13 stale `mod.rs` TODO comments replaced with accurate descriptions
- **[ALL] REFACTOR** — Stub handlers returning HTTP 501 (audit, branding, roles)
- **[ALL] REFACTOR** — `auth_middleware` rename complete throughout
- **[ALL] INFRA** — 4 empty Terraform modules → proper stubs with variable declarations
- **[ALL] SECURITY** — 10 security documents created/updated
- **[ALL] DOCS** — Scaffold plan written as `clippingtool-scaffold-plan.md`

---

## Architecture decisions locked (ADR references)

| Decision | Status | File |
|---|---|---|
| SvelteKit + Rust/Axum + PostgreSQL + Redis + MediaMTX | ✅ Locked | PRODUCTION-ARCHITECTURE.md |
| Three-plane separation (Control / Media / Processing) | ✅ Locked | PRODUCTION-ARCHITECTURE.md §2 |
| Supabase Auth RS256 JWT, port 5432 only | ✅ Locked | src/auth/middleware.rs |
| MediaMTX path = `live/<stream_key>` always | ✅ Locked | providers/mediamtx/mod.rs |
| `recordFormat: mpegts` — never fmp4 | ✅ Locked | mediamtx.yml.template, mediamtx/mod.rs |
| Stream key revealed once (creation + rotate-key) | ✅ Locked | streams/handlers.rs |
| 3-layer multi-tenancy (Rust auth → RLS → R2 namespacing) | ✅ Locked | migrations/005, providers/mod.rs |
| Redis TCP (`rediss://`) — no HTTP REST for BLPOP | ✅ Locked | queues/mod.rs (comment) |
| Worker stateless: BLPOP → FFmpeg → R2 → delete temp | ✅ Locked | ffmpeg/clip_copy.rs |
| No stream migration when adding capacity | ✅ Locked | PRODUCTION-ARCHITECTURE.md §25 |
| Vultr Mumbai as MVP provider | ✅ Locked | terraform/environments/mvp-vultr/ |
