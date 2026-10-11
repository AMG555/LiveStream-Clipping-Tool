# Runbook: Add a new MediaMTX node

Use this runbook when adding capacity to the media plane — either because existing nodes
are approaching the scheduling target or to expand to a new region.

---

## Prerequisites

- Access to `clippingtool-infra` repository
- SSH key registered on the target server
- Control plane API token with `media_node.register` permission
- Server provisioned and reachable (see Terraform in `clippingtool-infra/terraform/`)

---

## Step 1 — Provision the server

```bash
# From clippingtool-infra/
terraform -chdir=terraform/environments/production plan
terraform -chdir=terraform/environments/production apply
```

Note the new server's IP address from the Terraform output.

---

## Step 2 — Run the provisioning script

```bash
# From clippingtool-infra/
./scripts/provision-media-node.sh <server-ip> <region>

# Example:
./scripts/provision-media-node.sh 65.21.10.100 eu-west
```

This script will:
1. Apply OS hardening (disable root SSH, configure unattended-upgrades)
2. Configure and mount the NVMe drive at `/data`
3. Install Docker and required system packages
4. Clone `clippingtool-media-node` to `/opt/clippingtool/media-node`
5. Create `/opt/clippingtool/media-node/.env` from the `.env.example` template
6. Enable and start systemd units: `mediamtx.service`, `clippingtool-agent.service`

---

## Step 3 — Configure the node

SSH into the server and populate the `.env` file:

```bash
ssh admin@<server-ip>
sudo nano /opt/clippingtool/media-node/.env
```

Required values:
CONTROL_PLANE_URL=https://api.clippingtool.com
NODE_API_TOKEN=<generate from control plane admin UI>
NODE_REGION=eu-west
NVME_MOUNT_PATH=/data
DVR_RETENTION_HOURS=12
PORT=8085
NODE_READ_API_TOKEN=<shared-vpc-token>
R2_ACCESS_KEY_ID=<cloudflare-r2-key>
R2_SECRET_ACCESS_KEY=<cloudflare-r2-secret>
R2_ENDPOINT=https://<account-id>.r2.cloudflarestorage.com
R2_BUCKET=clippingtool-dvr-prod
NIC_MAX_MBPS=1000
MEDIAMTX_API_PORT=9997
MEDIAMTX_RTMP_PORT=1935
MEDIAMTX_SRT_PORT=8890
MEDIAMTX_HLS_PORT=8888
```

---

## Step 4 — Register the node

```bash
cd /opt/clippingtool/media-node
./agent/register.sh
```

Expected output:
```
Registering node with control plane...
Response: {"id": "mtx-XXXX", "state": "PROVISIONING", "region": "eu-west"}
Node registered successfully.
```

---

## Step 5 — Verify the agent is running

```bash
sudo systemctl status mediamtx.service
sudo systemctl status clippingtool-agent.service
sudo journalctl -u clippingtool-agent.service -f
```

Expect heartbeat log lines every 30 seconds:
```
{"level":"INFO","ts":"...","msg":"heartbeat sent","node_id":"mtx-XXXX","active_streams":0}
```

---

## Step 6 — Verify in the control plane

```bash
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/internal/media-nodes
```

The new node should appear with `state: "PROVISIONING"` transitioning to `"ACTIVE"` once
the first successful heartbeat is received.

---

## Step 7 — Check firewall rules

```bash
sudo ufw status
```

Expected open ports:
- `1935/tcp` — RTMP ingest (public)
- `8890/udp` — SRT ingest (public)
- `8888/tcp` — HLS playback (public)
- `8085/tcp` — Node segment read server (restricted to worker VPC / private network only)
- `9997/tcp` — MediaMTX API (restricted to control plane IP only)

---

## Step 8 — Verify new channel assignment

Create a test stream via the control plane UI or API. The scheduler should assign it to the
new node if it has lower load than existing nodes.

Check assignment:
```bash
curl -H "Authorization: Bearer <admin-token>" \
  https://api.clippingtool.com/v1/streams/<stream-id>
# Look for: "media_node_id": "mtx-XXXX"
```

---

## Rollback

If the node fails health checks:

```bash
# Set node state to OFFLINE via control plane
curl -X PATCH -H "Authorization: Bearer <admin-token>" \
  -d '{"state": "OFFLINE"}' \
  https://api.clippingtool.com/v1/internal/media-nodes/<node-id>
```

No streams will be assigned. Investigate the issue, then set state back to `ACTIVE` when resolved.

---

## See also

- [RUNBOOK-drain-media-node.md](RUNBOOK-drain-media-node.md)
- [Capacity planning](../architecture/ARCHITECTURE.md#13-mediamtx-capacity-planning)
- [Media node lifecycle](../architecture/ARCHITECTURE.md#25-media-node-lifecycle)
