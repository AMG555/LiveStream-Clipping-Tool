# Security Incident Response Runbook

**Classification:** INTERNAL — CONFIDENTIAL  
**Owner:** Engineering Lead  
**Last reviewed:** 2025-Q3  
**For data-breach-specific response:** see `BREACH_RUNBOOK.md`

---

## Quick reference: incident severity

| Level | Examples | Response |
|-------|---------|----------|
| **P0 — Critical** | RCE, confirmed data breach, credential exfiltration, cross-tenant data access | Immediate — all hands |
| **P1 — High** | Suspected breach, auth bypass, elevated error rates, unusual data access | Same-day investigation |
| **P2 — Medium** | Failed brute-force, DDoS, scan activity, single server failure | Next business hour |
| **P3 — Low** | Bot traffic, isolated API errors, minor config drift | Scheduled review |

**For P0 incidents involving personal data:** immediately switch to `BREACH_RUNBOOK.md`.

---

## Incident 1: R2 credential leaked to Git

**Severity:** P0 — treat as immediate compromise

### Step 1 — Revoke the credential FIRST (before doing anything else)
```
1. Go to Cloudflare Dashboard → R2 → Manage API tokens
2. Delete the leaked token immediately
3. Record: time of revocation
```

### Step 2 — Assess the damage
```
1. Check Cloudflare R2 access logs for the leaked credential
   → Was it used after being committed? By whom? When?
2. Identify what objects were accessible under that credential
   → Was it scoped to all objects or specific prefix?
3. Identify affected customer orgs (R2 prefix: org/{uuid}/)
```

### Step 3 — Create new scoped credential
```
1. Create new R2 API token with minimum required permissions
2. Update secrets manager with new token
3. Redeploy API + worker with new token
4. Verify services working with new credential
```

### Step 4 — Purge Git history
```
# See SECRET-SCANNING.md for full git-filter-repo procedure
# NOTE: Purging Git history does NOT undo the exposure — it prevents future exposure.
# The credential must be considered compromised regardless of history purge.
git filter-repo --path <the-leaked-file> --invert-paths --force
git push origin --force --all
```

### Step 5 — If customer data was accessed
Escalate to `BREACH_RUNBOOK.md` for DPDP Act notification procedures.

---

## Incident 2: MediaMTX critical vulnerability

**Severity:** P0–P1 depending on CVSS and exploitation status

### Step 1 — Assess exposure
```
1. Read the CVE/advisory
2. Determine: does the vulnerability affect your specific usage?
   - RTMP ingest only? → affects Internet-exposed surface
   - Internal API only? → lower urgency (port 9997 is firewall-restricted)
   - Recording module? → may affect all media nodes
3. Is this in CISA KEV (actively exploited)? → P0 emergency
```

### Step 2 — Immediate mitigation (if P0)
```
If RCE via RTMP:
1. Consider temporarily taking RTMP port offline via Cloudflare/firewall
   → This stops live streams but protects the system
2. Communicate to affected customers

If API-only vulnerability:
1. Verify port 9997 is blocked externally (it should be)
   sudo ufw status | grep 9997
2. Verify from external IP:
   curl -m 3 http://<public-ip>:9997/v3/paths/list
   → Should timeout
```

### Step 3 — Patch
```
1. Download new MediaMTX release
2. Verify artifact checksum:
   sha256sum mediamtx_vX.X.X_linux_amd64.tar.gz
   # Compare against checksum published in GitHub release

3. Deploy to staging / test node first
4. Run synthetic stream test
5. Deploy to production nodes using drain procedure:
   - Drain MTX-01 (RUNBOOK-drain-media-node.md)
   - Patch and restart MTX-01
   - Verify MTX-01 working
   - Drain MTX-02
   - Patch and restart MTX-02
   - Restore full capacity
```

### Step 4 — Verify and document
```
1. Confirm updated version running on all nodes
2. Update version matrix (VULNERABILITY-MANAGEMENT.md)
3. Add entry to vulnerability log
```

---

## Incident 3: Database credential leaked

**Severity:** P0 — immediate action required

### Step 1 — Rotate immediately
```
1. Supabase Dashboard → Database → Reset DB password
2. Record: old password revoked at [time]
3. Update secrets manager with new password
4. Redeploy API with new DATABASE_URL
5. Verify API connects (port 5432, session mode) and serves requests
```

### Step 2 — Terminate old sessions
```sql
-- On the database directly (using superuser):
SELECT pg_terminate_backend(pid)
FROM pg_stat_activity
WHERE datname = 'clippingtool'
  AND pid <> pg_backend_pid();
```

### Step 3 — Audit access
```
1. Review Supabase database access logs for the period the old credential was valid
2. Look for: unexpected IPs, unusual query patterns, bulk SELECT/export
3. Check audit_logs table for suspicious activity
```

### Step 4 — Scope of exposure
```
If the credential was the app role (clippingtool_app):
→ Exposed: tenant data scoped to what RLS allows (not superuser access)
→ RLS still applies for app role connections

If the credential was the superuser/admin role:
→ Exposed: ALL tenant data, all schemas
→ Escalate to BREACH_RUNBOOK.md
```

---

## Incident 4: Cross-tenant data access discovered

**Severity:** P0 — stop everything

### Step 1 — Contain
```
1. Take the affected endpoint offline immediately (return 503)
   OR apply strict rate limiting while investigating
2. Record: time of discovery, affected endpoint, affected tenants
```

### Step 2 — Investigate
```
1. Review application code for the affected handler:
   - Is organization_id checked?
   - Is RLS active (session variable set before query)?
   - Is the RLS policy correct for this table?

2. Query audit_logs for affected time window:
   SELECT * FROM audit_logs
   WHERE action = '<affected action>'
   ORDER BY created_at DESC
   LIMIT 100;

3. Determine: which tenants' data was accessed by which users?
```

### Step 3 — Fix
```
1. Fix the authorization bug:
   - Add missing handler-level org check, OR
   - Fix broken RLS policy (requires migration)
2. Test fix with authorization test suite (AUTHORIZATION-TEST-SPEC.md)
3. Deploy fix
4. Re-enable endpoint
```

### Step 4 — Notify
```
If any tenant's data was accessed by another tenant:
→ Escalate to BREACH_RUNBOOK.md
→ Notify affected tenants
→ Assess DPDP Act notification requirements
```

---

## Incident 5: FFmpeg worker compromise suspected

**Severity:** P1–P0 depending on extent

Signs of compromise:
- Worker process spawning unexpected child processes
- Unexpected network connections from worker host
- Unusual disk activity (data exfiltration)
- Elevated CPU from non-FFmpeg processes

### Step 1 — Isolate
```
1. Drain the affected worker (RUNBOOK-drain-ffmpeg-worker.md)
2. Once drained, firewall the worker from all internal network:
   sudo ufw deny from any to any
3. Worker is now isolated — jobs will fail rather than be processed
```

### Step 2 — Investigate
```
1. Review process list:
   ps auxf
   
2. Review network connections:
   ss -tlnp
   netstat -tlnp
   
3. Review recent job history — what media was processed?
   SELECT * FROM processing_jobs
   WHERE worker_id = '<compromised-worker-id>'
   ORDER BY started_at DESC LIMIT 20;
   
4. Review temp directory for unexpected files:
   ls -la /tmp/ (or worker temp directory)
```

### Step 3 — Assess blast radius
```
FFmpeg worker has access to:
- Redis (job queue) → check for malicious job injection
- R2 (write access for output) → check for unexpected R2 uploads
- NO direct PostgreSQL access (correct architecture)
- NO MediaMTX API access

The worker does NOT have access to:
- Database credentials
- Supabase Auth credentials
- Other tenants' job queues (per pool type)
```

### Step 4 — Recover
```
1. Provision new worker from clean image
2. Verify new worker is healthy
3. Investigate root cause: which media file triggered the issue?
4. Report FFmpeg vulnerability to upstream if applicable
5. Update FFmpeg to patched version
```

---

## Incident 6: Suspected DDoS / traffic abuse

**Severity:** P2–P1

### Step 1 — Identify pattern
```
1. Check Cloudflare Analytics → Traffic tab
   → Where is traffic coming from?
   → Which endpoints are being hit?

2. Check API error logs
   → High 4xx or 5xx rate?
   → Specific endpoint?
```

### Step 2 — Cloudflare-level response
```
1. For volumetric DDoS:
   → Enable "Under Attack" mode in Cloudflare
   → Cloudflare handles this automatically for most cases

2. For targeted API abuse:
   → Add Cloudflare rate limit rule for the abused endpoint
   → Block specific IP/ASN if identified

3. For auth brute-force:
   → Supabase Auth adaptive lockout should be handling this
   → Add Cloudflare rate limit: 5 req/min to /v1/auth/* from same IP
```

### Step 3 — Monitor and confirm
```
1. Monitor traffic reduction after mitigation
2. Verify legitimate users are not blocked
3. Adjust rules as needed
```

---

## Incident 7: Server unreachable / media node down

**Severity:** P1–P2

### If API server is down
```
1. Check other API server instances (load-balanced — others should be serving traffic)
2. SSH into affected server from allowed IP
3. Check service status:
   docker ps
   systemctl status clippingtool-api
4. Review application logs:
   docker logs clippingtool-api --tail 100
5. If unrecoverable: provision new instance from Dockerfile + config
   → API is stateless — no data loss
```

### If MediaMTX node is down
```
1. Check orchestrator health endpoint — should auto-detect failure
2. Verify: is the node marked OFFLINE in media_nodes table?
3. Assess: which streams were assigned to this node?
4. Notify affected customers (streams are down on this node)
5. Recover or replace node per RUNBOOK-add-media-node.md
6. Reassign streams to healthy nodes (orchestrator DRAINING → new node)

IMPORTANT: Local NVMe DVR data on a destroyed node may not be recoverable.
R2-archived segments (older segments synced to R2) are safe.
```

---

## Post-incident requirements

After every P0 or P1 incident:

```
[ ] Timeline reconstructed: detection → containment → resolution
[ ] Root cause identified (5 Whys or equivalent)
[ ] Customer notification completed (if required by DPDP Act)
[ ] Incident report written and stored in docs/security/incidents/
[ ] THREAT-MODEL.md updated if new attack vector identified
[ ] Preventive controls added to P0-SECURITY-CHECKLIST.md
[ ] Regression test added to AUTHORIZATION-TEST-SPEC.md (for auth/authz incidents)
[ ] VULNERABILITY-MANAGEMENT.md vulnerability log updated
[ ] Post-mortem shared with relevant team members
```

---

## Contact list

> Fill these in before accepting customer traffic.

| Role | Contact |
|------|---------|
| Engineering on-call | [Fill before launch] |
| CTO / Engineering Lead | [Fill before launch] |
| Legal counsel | [Fill before launch] |
| Grievance Officer | grievance@clippingtool.com |
| Cloudflare support | https://support.cloudflare.com |
| Vultr support | https://www.vultr.com/support/ |
| Supabase support | https://supabase.com/support |
| Data Protection Board (India) | [Official DPB contact when portal launches] |

---

*This runbook must be reviewed after every incident and at least quarterly.*
*Keep a copy accessible offline — a breach may affect your online access.*
