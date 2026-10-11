# Implementation Plan: Architecture Rev 2, Load Test & Security Hardening

## Overview
Update ClippingTool codebase to match Architecture Revision 2, Load Test Plan, and Security Threat Model. Hardens the media plane for 24/7 news operations: autonomous media agent with durable SQLite outbox, direct R2 segment shipping with bandwidth throttling, 60s directory scanner, 5-tier disk pressure policy, node-local ingest auth, hybrid DVR (48h R2 / 12h local) with hourly sealed manifests, exact-retention sweeper, disaster-recovery index rebuild, weekly restore tester, chunk-parallel re-encode pipeline (>2m clips), 360p review proxy generation, news signal-quality probe (black/freeze/silence), and provider boundary cleanup.

## Architecture Decisions
1. **Autonomous Media Node:** `clippingtool-media-node/agent` ships segments directly to R2 DVR bucket with 4 parallel uploads, 30% NIC egress cap. Survives control plane outages.
2. **Deterministic Layout:** `dvr/{tenant_id}/{stream_id}/{YYYY}/{MM}/{DD}/{HH}/{start_epoch_ms}_{seq}.ts`.
3. **Hardened Hybrid DVR:** 48h total (per-tenant `dvr_window_hours`), 12h local on node NVMe. Segment outbox in SQLite with fsync. Hourly `MANIFEST.json`.
4. **Node-Local Ingest Auth:** MediaMTX validates on node via cached credentials/JWT. Zero per-connection HTTP callbacks to API.
5. **Provider Monolith:** MediaMTX is the sole provider. Remove `antmedia/` and dynamic capability discovery.
6. **Chunk-Parallel Processing:** Re-encodes > 2m split into 20-30s chunk tasks; audio processed once for whole clip; 360p review proxy produced first.
7. **News Signal Probe:** Per-segment worker task pulling from R2 to detect black frames, frozen video, silent audio without loading media node.

## Task Breakdown

### Phase 1: Autonomous Media Agent
- [ ] Task 1.1: SQLite Outbox Engine (`outbox.rs`) in media-agent with durable state transitions.
- [ ] Task 1.2: Direct R2 Segment Uploader (`r2_uploader.rs`) with 30% NIC throttle and ETag/size verification.
- [ ] Task 1.3: 60s Directory Scanner (`scanner.rs`) as authoritative source of truth.
- [ ] Task 1.4: 5-Tier Disk Pressure Policy & Local Retention (`disk_guard.rs`).
- [ ] Task 1.5: Authenticated Local Segment HTTP Server (`read_server.rs`) on node for DVR-09 worker reads.
- [ ] Task 1.6: Chrony NTP Clock Drift Monitor (`clock.rs`) and heartbeat reporting.
- [ ] Task 1.7: Node-Local Credential Cache (`credentials.rs`) for MediaMTX auth.

### Phase 2: Ingest Auth & MediaMTX Configuration
- [ ] Task 2.1: Update `mediamtx.yml.template` to 4s segment duration and node-local auth (remove HTTP callbacks).
- [ ] Task 2.2: Add SRT passphrase support to ingest configuration.

### Phase 3: Database & Hardened DVR Engine (`clippingtool-api`)
- [ ] Task 3.1: Database migration (`027_hybrid_dvr_v2.sql`) adding `seq`, `wall_start`, `wall_end`, `pts_start`, `pts_end`, `discontinuity`, `object_key`, `checksum`, `verified_at` to `recording_segments`, `dvr_window_hours` to `organizations`, and `hourly_manifests` table.
- [ ] Task 3.2: Hourly Seal Job (`seal_hour.rs`) writing `MANIFEST.json` and recording sealed hours.
- [ ] Task 3.3: Exact Retention Sweeper (`expire_segments.rs`) enforcing tenant window.
- [ ] Task 3.4: Disaster Recovery Index Rebuild (`rebuild_index.rs`) from R2 manifests.
- [ ] Task 3.5: Automated Weekly Restore Tester (`restore_test.rs`).
- [ ] Task 3.6: Enforce tenant `dvr_window_hours` in `clips/service.rs` (CLIP-08).
- [ ] Task 3.7: Provider cleanup - remove `antmedia` provider and capability discovery; keep MediaMTX only.
- [ ] Task 3.8: Dual bucket configuration in API (`r2_dvr_bucket` vs `r2_clips_bucket`).
- [ ] Task 3.9: Add new domain events (`SignalAlert`, `RecordingSuspended`, etc.) in `events.rs`.

### Phase 4: Worker Chunk-Parallel Pipeline & News Probe (`clippingtool-worker`)
- [ ] Task 4.1: News Signal Probe (`signal_probe.rs`) with `blackdetect`, `freezedetect`, `silencedetect`.
- [ ] Task 4.2: Chunk-Parallel Re-encode Pipeline (`chunk_pipeline.rs`) for > 2m clips with whole-clip single-pass audio.
- [ ] Task 4.3: 360p Review Proxy generation ahead of master clip.
- [ ] Task 4.4: Hybrid Read Path Client (node HTTP -> R2 presigned URL fallback).

### Phase 5: Verification & Unit Tests
- [ ] Task 5.1: Unit tests for media-agent outbox, scanner, disk guard, and clock drift.
- [ ] Task 5.2: Unit tests for API seal_hour, rebuild_index, expire_segments, and dvr_window_hours check.
- [ ] Task 5.3: Unit tests for worker signal probe, chunk pipeline, and hybrid read.
- [ ] Task 5.4: Run workspace tests and confirm passing.
