# Todo Checklist

## Phase 1: Media Node Autonomous Agent
- [x] Task 1.1: SQLite Outbox Engine (`outbox.rs`) with crash-safe states
- [x] Task 1.2: Direct R2 Segment Uploader (`r2_uploader.rs`) with 30% NIC limit & ETag verification
- [x] Task 1.3: 60s Directory Scanner (`scanner.rs`) as source of truth
- [x] Task 1.4: 5-Tier Disk Pressure Policy (`disk_guard.rs`) & local cleanup
- [x] Task 1.5: Authenticated Local Segment HTTP Server (`read_server.rs`) for workers
- [x] Task 1.6: Clock Drift Monitor (`clock.rs`) with chrony NTP checks
- [x] Task 1.7: Node-Local Credential Cache (`credentials.rs`) for MediaMTX auth

## Phase 2: Ingest Auth & MediaMTX Configuration
- [x] Task 2.1: Update `mediamtx.yml.template` (node auth, 4s segments, remove HTTP callbacks)
- [x] Task 2.2: Add SRT passphrase support in ingest config

## Phase 3: Database & Hardened DVR Engine (`clippingtool-api`)
- [x] Task 3.1: Migration `027_hybrid_dvr_v2.sql` (schema updates for DVR v2)
- [x] Task 3.2: Hourly Seal Job (`seal_hour.rs`) with `MANIFEST.json`
- [x] Task 3.3: Exact Retention Sweeper (`expire_segments.rs`)
- [x] Task 3.4: Disaster Recovery Index Rebuild (`rebuild_index.rs`)
- [x] Task 3.5: Automated Weekly Restore Tester (`restore_test.rs`)
- [x] Task 3.6: Enforce tenant `dvr_window_hours` in `clips/service.rs` (CLIP-08)
- [x] Task 3.7: Provider cleanup (remove AntMedia, keep MediaMTX only)
- [x] Task 3.8: Dual bucket configuration in API (`r2_dvr_bucket` / `r2_clips_bucket`)
- [x] Task 3.9: Domain events update (`SignalAlert`, `RecordingSuspended`) in `events.rs`

## Phase 4: Worker Chunk-Parallel Pipeline & News Probe (`clippingtool-worker`)
- [x] Task 4.1: News Signal Probe (`signal_probe.rs`) with black/freeze/silence detection
- [x] Task 4.2: Chunk-Parallel Re-encode Pipeline (`chunk_pipeline.rs`) for > 2m clips
- [x] Task 4.3: 360p Review Proxy generation
- [x] Task 4.4: Hybrid Read Path Client in worker (media-agent HTTP -> R2 fallback)

## Phase 5: Verification & Unit Tests
- [x] Task 5.1: Media-agent unit tests (outbox, scanner, disk guard, clock)
- [x] Task 5.2: API unit tests (seal, rebuild, sweeper, dvr window check)
- [x] Task 5.3: Worker unit tests (signal probe, chunk pipeline, hybrid read)
- [x] Task 5.4: Run test suite & verify
