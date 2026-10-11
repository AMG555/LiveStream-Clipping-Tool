# ADR-004: FFmpeg worker pool for video processing

**Date:** 2025-01-15
**Status:** Accepted

---

## Context

The platform must process video for:

- Near-instant clip extraction from DVR recordings (`-c copy` stream copy for no-transform clips)
- Trimming, concatenation, cropping, scaling (requires full transcode)
- Branding overlays (logo, watermark, text burn-in)
- Aspect ratio conversion (16:9 → 9:16 for social)
- Thumbnail extraction (single frame)
- Export to MP4 for download or publishing

Processing is:
- Asynchronous (editors should not wait synchronously for long encodes)
- Variable workload (bursty — many editors clipping simultaneously after a big live event)
- Independent from the live media plane (clipping one stream should never affect others)
- Cost-sensitive (re-encoding at scale is expensive; stream copy should be used when possible)

---

## Decision

Use a **pool of FFmpeg worker processes** that consume jobs from **Redis queues**.

Each worker is a Rust binary that:
1. Connects to Redis and polls one or more queues
2. Deserializes a job message (using `clippingtool-types` structs)
3. Builds and executes an FFmpeg command as a child process
4. Uploads the output to R2
5. Reports completion back to the control plane API

Workers are stateless. The number of workers scales independently of MediaMTX nodes.

---

## Consequences

**What becomes easier:**
- Adding processing capacity = provisioning a new server and registering it (no architecture change)
- Separate queues per job type allows priority routing (clip-copy jobs don't wait behind batch transcodes)
- Any worker can process any job type (no per-worker specialization required initially)
- FFmpeg's codec support covers every format and filter needed without additional libraries
- The copy path (`-c copy`) gives near-instant clips at minimal cost for no-transform requests
- GPU acceleration can be added later by adding GPU-capable workers to a dedicated queue

**What becomes harder:**
- Debugging failed FFmpeg invocations requires structured logging of the full FFmpeg command and stderr
- Long-running transcode jobs require timeout handling and dead-letter management
- FFmpeg binary must be installed on each worker server (mitigated by provisioning scripts)

**Critical design rule — copy vs transcode:**

```
User requests clip with no transformations:
  → clip-copy queue → FFmpeg: concat + -c copy → MP4
  Cost: near-zero CPU, fast

User requests clip with crop/scale/branding:
  → clip-transcode queue → FFmpeg: decode → filter → encode → MP4
  Cost: significant CPU, slow
```

The Rust API determines which queue a clip job goes to based on the requested operations.
This distinction is the primary cost control mechanism.

---

## Alternatives considered

### Managed video processing (Cloudflare Stream, Mux, AWS MediaConvert)

**Pros:** No infrastructure to manage, auto-scaling, SLA-backed

**Cons:**
- Per-minute pricing at scale is significantly more expensive than self-hosted FFmpeg
- Less control over codec parameters, quality settings, and latency
- Cloudflare Stream cannot process arbitrary TS segments from a self-hosted MediaMTX DVR
- Vendor lock-in for core processing functionality

**Rejected because:** Cost model is incompatible at scale. Self-hosted FFmpeg on dedicated servers
is 5–20× cheaper for the expected workload volume.

### GStreamer

**Pros:** Modular pipeline architecture, daemon mode, programmatic control

**Cons:**
- More complex to configure for common operations than FFmpeg one-liners
- Smaller community for the specific use cases (DVR segment concat, branding overlays)
- Less documentation for the exact FFmpeg filter patterns needed

**Rejected because:** FFmpeg has better documentation and a larger community for the specific
operations required. The FFmpeg CLI is also simpler to wrap in a Rust subprocess builder.

### FFmpeg running as a persistent daemon (via stdin control)

**Pros:** Avoids process spawn overhead per job

**Cons:**
- Managing state in a long-running FFmpeg process is complex
- A crash affects all in-flight jobs on that process
- Per-job process isolation is safer and easier to reason about

**Rejected because:** Process-per-job provides better isolation and crash recovery.
