# FFmpeg worker module interface.
#
# Provider-specific implementations:
#   providers/vultr/worker/   ← MVP (Vultr Mumbai, 4 vCPU / 8 GB)
#   providers/hetzner/worker/ ← Scale (dedicated, 16–32 core)
#   providers/aws/worker/     ← Cloud (c6i.xlarge+, auto-scaling)
#
# FFmpeg workers are STATELESS queue consumers.
# They hold zero application data — all outputs go to R2.
# Adding workers requires no changes to existing nodes or running jobs.
#
# MVP spec (Vultr Mumbai):
#   4 vCPU / 8 GB RAM / 180 GB NVMe / ~$48/month
#   WORKER_POOL_TYPE=all, MAX_CONCURRENCY=4
#   Good for: 3–4 streams, all job types handled by one worker
#
# Scale spec (Hetzner dedicated):
#   16–32 cores / 32–64 GB RAM / 1–2 TB NVMe
#   WORKER_POOL_TYPE=copy or cpu (pool-separated)
#
# See docs/servers/processing/CAPACITY.md for the full scaling decision tree.
