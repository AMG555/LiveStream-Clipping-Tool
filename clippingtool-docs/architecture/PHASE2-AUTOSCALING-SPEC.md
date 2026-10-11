# Phase 2 Autoscaling Specification & Architecture Plan
**ClippingTool Cloud-Native Elastic Infrastructure (Without Kubernetes)**

---

## 1. Executive Summary

ClippingTool Phase 2 introduces **fully automated, elastic infrastructure provisioning** driven by:
1. **Redis queue depth** (for FFmpeg workers).
2. **Stream lifecycle events** (for 1:1 MediaMTX nodes).

Rather than adopting Kubernetes (which introduces heavy control plane fees, CNI/mesh networking latency, and high operational complexity for live video), Phase 2 leverages direct **Vultr Cloud REST API** with pre-baked VM snapshots.

### Core Architecture Tenets
- **Warm Anchor Worker**: 1 baseline worker VM remains active 24/7. Ensures **zero cold-start latency** (< 50ms job pick-up) for normal traffic.
- **On-Demand Burst Workers**: Ephemeral worker VMs spin up in parallel only when Redis queue builds up, and destroy themselves when idle.
- **1:1 Media Server per Channel**: Dedicated single-tenant VM per 24/7 stream. Guarantees NVMe I/O isolation, zero noisy-neighbor frame drops, and predictable 24h rolling DVR buffers.
- **Graceful Draining**: Worker nodes never terminate mid-transcode; they finish active jobs, stop polling Redis, and signal safe shutdown.

---

## 2. Worker Plane Autoscaling (Queue-Driven)

```
                            ┌────────────────┐
                            │  Postgres DB   │
                            └───────┬────────┘
                                    │
┌──────────────┐             ┌──────▼─────────┐
│ Editor / Web │──Create───► │  Axum Rust API │
└──────────────┘             └──────┬─────────┘
                                    │ Push Job
                                    ▼
                         ┌───────────────────────┐
                         │   Redis Job Queues    │
                         │ ct:queue:clip-copy-*  │
                         │ ct:queue:clip-trans-* │
                         └──────────┬────────────┘
                                    │
                                    ├─── BRPOP ──► [Worker 1: Warm Anchor (Always On)]
                                    │
           ┌────────────────────────┴────────────────────────┐
           │ Auto-Scaler Daemon (Polls Queue Depth every 15s)│
           └────────────────────────┬────────────────────────┘
                                    │
               Queue > 10 for 60s?  │  Queue == 0 for 15m?
                                    ▼
                     ┌───────────────────────────────┐
                     │     Cloud Provider API        │
                     │       (Vultr REST API)         │
                     ├──────────────┬────────────────┤
                     │ POST /v2/inst│ DELETE /v2/inst│
                     └──────┬───────┴────────┬───────┘
                            ▼                ▼
                 [Worker 2 (Burst)]   [Worker 2 Destroyed]
                 [Worker 3 (Burst)]   [Worker 3 Destroyed]
```

### 2.1 Trigger Metrics & Scaling Thresholds

The autoscaler monitors Redis list lengths (`LLEN`) and oldest job wait times:

| Metric | Measurement | Scale-Up Action | Scale-Down Action |
|---|---|---|---|
| **Transcode Queue Depth** | `LLEN ct:queue:clip-transcode-*` | `> 10` jobs sustained for 60s | `== 0` sustained for 15 mins |
| **Oldest Job Age** | `now - enqueued_at` of head job | `> 45s` wait time | `< 5s` wait time |
| **Max Burst Ceiling** | Active worker instances | Cap at **5 burst VMs** (configurable) | Floor at **1 Warm Anchor** |

### 2.2 Lifecycle & Graceful Drain Protocol

A burst worker must never be destroyed while FFmpeg is active:

1. **Scale-Down Decision**: Autoscaler identifies burst VM `w-burst-02` for termination.
2. **Drain Signal**: Autoscaler writes Redis key `ct:worker:w-burst-02:drain = 1` (or sends HTTP POST to worker port).
3. **Worker Transition**:
   - `clippingtool-worker` detects drain flag.
   - Sets internal state to `WorkerState::Draining`.
   - Stops issuing `BRPOP` requests on Redis queues.
   - Completes active FFmpeg process -> uploads finished MP4 to Cloudflare R2 -> sends webhook to API.
   - Removes temporary scratch directory (`/tmp/clippingtool/job-<id>`).
4. **Safe Termination**: Worker signals completion to Redis `ct:worker:w-burst-02:drained = 1`. Autoscaler issues Cloud API `DELETE /v2/instances/{id}`.

### 2.3 Cloud API Implementation (Vultr)

Pre-baked snapshot image (`clippingtool-worker-vX.Y`) boots in ~35–45 seconds with Docker and systemd pre-configured.

```bash
# Example Autoscaler Provisioning Call:
curl -X POST "https://api.vultr.com/v2/instances" \
  -H "Authorization: Bearer ${VULTR_API_KEY}" \
  -H "Content-Type: application/json" \
  -d '{
    "region": "bom",
    "plan": "vhp-4c-8gb",
    "snapshot_id": "snap-worker-prod-golden",
    "label": "clippingtool-worker-burst",
    "user_data": "BASE64_USER_DATA_WITH_REDIS_CREDS"
  }'
```

### 2.4 Heavy Job Segregation (>10m Newsroom Clips)

To eliminate **Head-of-Line (HoL) Blocking** in newsrooms:

- **Problem**: A 25-minute re-encode job running on the main worker ties up CPU for 15 minutes, blocking 30-second breaking news clips.
- **Routing Invariant**:
  - Clips $\le 10$ minutes: Enqueued to `ct:queue:clip-transcode` (consumed by standard CPU pool).
  - Clips $> 10$ minutes: Enqueued to `ct:queue:clip-transcode-heavy`.
- **Targeted Burst Provisioning**:
  - When `LLEN ct:queue:clip-transcode-heavy > 0`, the autoscaler provisions a **High-CPU burst VM (8 or 16 vCPU)** running `WORKER_POOL_TYPE=heavy`.
  - The high-CPU VM encodes the 25-minute piece at ~5x real-time speed in **under 5 minutes**.
  - The main worker continues processing quick newsroom cuts with zero interruption.
  - Upon job completion and queue drain, the heavy burst VM is destroyed immediately.
  - **Cost per 25-minute export**: ~**$0.02 – $0.05** (billed for ~5 minutes runtime).

---

## 3. Media Plane Autoscaling (Stream-Driven 1:1)

```
                       User requests New Channel
                                   │
                                   ▼
                  POST /v1/streams (Control Plane API)
                                   │
                                   ▼
              Does an ACTIVE idle Media Node exist in region?
                                   │
                 ┌─────────────────┴─────────────────┐
                 ▼ (YES)                             ▼ (NO)
          [Assign Stream]                     [Cloud API Hook]
     RTMP URL returned < 100ms           POST /v2/instances (snapshot)
                                                     │ (~45s boot)
                                         Media Node Agent sends heartbeat
                                                     │
                                             [Node ACTIVE in DB]
                                                     │
                                              [Assign Stream]
```

### 3.1 1:1 Node Isolation Invariants
- Each media node declares `capacity = 1` in `media_nodes` table.
- Orchestrator placement algorithm in [scheduler.rs](file:///d:/PROJECTS/FREELANCE/Clippingtool/clippingtool-api/src/media_orchestrator/placement/scheduler.rs) allocates exactly 1 channel per server.
- **Dedicated NVMe DVR buffer**: 160 GB NVMe records 12h rolling TS segments locally, with continuous sync to Cloudflare R2 for up to 48h total DVR retention.

### 3.2 The Warm Buffer Strategy (Zero Wait Ingest)
To prevent broadcasters from waiting 45 seconds when creating a stream:
- The orchestrator maintains **1 warm idle media node** in each primary operating region (e.g. `ap-south-1` Mumbai).
- When User A claims the warm node, the orchestrator immediately triggers a background API call to provision the *next* warm node in standby.
- Broadcaster gets their RTMP ingest key **instantly (< 1 second)**.

---

## 4. Cost Optimization Matrix

### Comparing Phase 2 Cloud API Scaling vs Kubernetes (K8s)

| Scenario | Kubernetes (EKS / GKE) | ClippingTool Phase 2 (Cloud API) |
|---|---|---|
| **Cluster Baseline** | $73/mo control plane + $60 LB + $50 logging = **$183/mo minimum** | **$0 extra**. Only pay for running servers. |
| **Worker Inefficiency** | 1.5 GB RAM + 1 vCPU lost per node to K8s daemons | **99% CPU/RAM allocated to FFmpeg**. |
| **Burst Scaling Cost** | Pay for over-provisioned node pools waiting for pods | Pay per second/hour only during actual video export bursts. |
| **10 Channels + 500 Daily Clips** | **~$650 / month** | **~$190 / month** |

---

## 5. Phase 2 Implementation Roadmap & Tasks

### Milestone 1: Cloud API Client Module in Control Plane
- [ ] Add `clippingtool-api/src/cloud_provider/` module (Vultr adapter).
- [ ] Implement `create_vm(spec, role, region)` and `destroy_vm(instance_id)`.
- [ ] Secure API credentials in environment / Vault.

### Milestone 2: Worker Autoscaler Loop
- [ ] Build standalone `autoscaler` worker daemon (or async tokio background task in API).
- [ ] Implement Redis queue depth polling and debounce timer (scale-up cooldown: 3 mins, scale-down cooldown: 15 mins).
- [ ] Implement `WorkerState::Draining` in [clippingtool-worker/src/lifecycle/mod.rs](file:///d:/PROJECTS/FREELANCE/Clippingtool/clippingtool-worker/src/lifecycle/mod.rs).

### Milestone 3: Golden Snapshots & Packer/Cloud-Init
- [ ] Create Packer / cloud-init template for `clippingtool-worker` golden image.
- [ ] Create Packer template for `clippingtool-media-node` golden image.
- [ ] Target VM boot-to-heartbeat time under 45 seconds.

### Milestone 4: Orchestrator Integration
- [ ] Wire `select_node()` fallback to trigger `cloud_provider::provision_media_node()` when 0 eligible nodes available.
- [ ] Wire stream deletion / archiving to trigger node teardown.
