# Security Operations Calendar

**Classification:** INTERNAL  
**Owner:** Engineering Lead  
**Purpose:** Repeatable security maintenance schedule for a solo/small team operating a production SaaS.

> **The goal is not to remember security. The goal is to have a system that tells you.**
> Automate the 80% that can be automated. The calendar covers the remaining 20%.

---

## Daily (automated — no manual action required unless alert fires)

These checks run automatically. You only act if an alert fires.

| Check | How automated | Action if alert |
|-------|---------------|-----------------|
| Critical CVEs affecting stack | GitHub Dependabot + cargo audit CI | Triage immediately; escalate per VULNERABILITY-MANAGEMENT.md |
| CISA KEV new entries | RSS feed / CVE subscription | Triage immediately if it affects your components |
| Failed authentication spike | Monitoring alert (>50 failures/15min) | Investigate; consider IP block via Cloudflare |
| Server health (CPU, RAM, disk) | Prometheus + alerting | Investigate per runbook |
| MediaMTX node health | Health endpoint + monitoring | See RUNBOOK-add-media-node.md |
| FFmpeg worker health | Worker heartbeat monitor | Investigate queue stall |
| Disk > 80% on media node | Monitoring alert | Trigger DVR cleanup; consider adding capacity |
| Backup job status | Backup job completion webhook | Investigate and retry; escalate if >24h gap |
| Abnormal R2 usage spike | Cloudflare R2 billing/usage alert | Check for misconfigured presigned URL or data exfil |
| Abnormal API error rate | Monitoring alert (5xx > threshold) | Investigate; check for attack pattern |

---

## Weekly tasks (manual — ~30 minutes)

### Every Monday

**Security advisories review:**

```
[ ] Check MediaMTX releases: https://github.com/bluenviron/mediamtx/releases
    → New release? Read release notes. Check security section. Plan update.

[ ] Check FFmpeg security page: https://ffmpeg.org/security.html
    → New CVE? Check if it affects your processing path. Plan patch if needed.

[ ] Check cargo audit output from latest CI run
    → Any new HIGH/CRITICAL advisories? Triage immediately.

[ ] Check npm audit output from latest CI run
    → Any new HIGH/CRITICAL advisories? Triage immediately.

[ ] Review Ubuntu Security Notices (USN): https://ubuntu.com/security/notices
    → New kernel/OpenSSH/Docker CVE? Schedule patching.
```

**Infrastructure review:**

```
[ ] Review expected vs actual open ports on MediaMTX nodes
    Expected: 1935 (RTMP), 8888 (HLS), 22 (SSH from allowed IPs)
    Unexpected port → ALERT 🚨

[ ] Verify MediaMTX API (port 9997) is NOT reachable from Internet
    curl -m 5 http://<media-node-public-ip>:9997/v3/paths/list
    → Should time out or refuse from external IP

[ ] Review authentication failure logs from past 7 days
    → Spike in failures? Investigate source.

[ ] Review MediaMTX authentication failure logs
    → Probe/scan activity? Consider adding source IP blocks.

[ ] Check R2 usage trends
    → Unusual growth? Investigate.

[ ] Check FFmpeg worker failure rate
    → Elevated failures? Check for malicious job payloads or FFmpeg bug.
```

---

## Monthly tasks (manual — ~2 hours)

Schedule a recurring calendar event: **first Tuesday of each month, security maintenance window.**

### Access review

```
[ ] Review who has SSH access to each server
    → Remove former employees, unused keys, old CI keys
    → Verify: PasswordAuthentication no, PermitRootLogin no

[ ] Review Supabase Auth users with Owner/Admin roles
    → Remove stale admin accounts

[ ] Review Cloudflare API token inventory
    → Revoke tokens not used in >30 days
    → Confirm each token is scoped to minimum permissions

[ ] Review R2 access credentials
    → Which service accounts have R2 access?
    → Any that should be rotated or revoked?

[ ] Review GitHub repository access
    → Any external collaborators that no longer need access?
    → Are branch protection rules still active?
```

### Secret inventory check

```
[ ] Walk through the secret inventory (ASSET-INVENTORY.md → Secrets section)
    → Any secrets approaching rotation deadline?
    → Any secrets that haven't been rotated in >90 days?
    → Any secrets that aren't documented?

[ ] Rotate: R2 credentials (quarterly cadence unless earlier rotation triggered)
[ ] Rotate: Database app role password (quarterly cadence)
[ ] Rotate: Redis auth token (quarterly cadence)
[ ] Review: MediaMTX stream credentials for inactive streams (revoke unused)
[ ] Review: Social OAuth token inventory — which are active/expired?
```

### Server patching

```
[ ] On each server:
    sudo apt update
    sudo apt upgrade -y --with-new-pkgs

[ ] Reboot servers needing kernel updates:
    - API servers: one at a time (stateless, load-balanced)
    - Media nodes: drain first (RUNBOOK-drain-media-node.md)
    - Workers: drain first (RUNBOOK-drain-ffmpeg-worker.md)

[ ] Verify services started correctly post-reboot
[ ] Update version matrix (VULNERABILITY-MANAGEMENT.md)
```

### Backup restore test

```
[ ] Select a recent PostgreSQL backup
[ ] Restore to isolated test environment (NOT production)
[ ] Verify: database starts, schema is correct, sample tenant data is readable
[ ] Verify: application can connect and authenticate against restored DB
[ ] Record: restore time, any issues encountered
[ ] Document result in backup log

A backup you've never restored is not a proven backup.
```

### Cloudflare review

```
[ ] Review DNS records — any unexpected entries?
[ ] Review WAF rules — any that need updating?
[ ] Review rate limit rules — still appropriate thresholds?
[ ] Review R2 bucket policy — still private? CORS still restricted?
[ ] Review Pages deployment settings — no accidental exposure of server-side secrets?
[ ] Review Cloudflare Access policies (admin gateway, if used)
[ ] Check TLS settings: minimum version still TLS 1.2+
```

### Dependency update run

```
[ ] Run cargo update in clippingtool-api and clippingtool-worker
[ ] Run cargo audit — confirm clean
[ ] Run npm update in clippingtool-web
[ ] Run npm audit — confirm clean
[ ] Run full test suite
[ ] Deploy to staging
[ ] Deploy to production
[ ] Update version matrix
```

---

## Quarterly tasks (manual — half-day)

Schedule: **first week of January, April, July, October.**

### Full vulnerability assessment

```
[ ] Run full cargo audit --json — export and review all advisories
[ ] Run npm audit --json — export and review all advisories
[ ] Run Trivy (or equivalent) against all container images
[ ] Review CVEs published in past 90 days for all components in version matrix
[ ] Check CISA KEV for new entries affecting your stack
[ ] Update vulnerability log (VULNERABILITY-MANAGEMENT.md)
```

### Authorization and isolation test

```
[ ] Run full authorization test suite:
    - Tenant isolation (cross-tenant access returns 403/404)
    - RBAC (Editor cannot perform Admin operations)
    - IDOR (object ID manipulation returns 403/404)
    - Expired/revoked JWT rejection
    - service_role JWT rejection
    - SSRF test (private IP URLs blocked)

[ ] Test MediaMTX authentication:
    - Publish with invalid stream key → rejected
    - Read without authorization → rejected (for private streams)
    - MediaMTX API from external IP → blocked

[ ] Test FFmpeg sandbox:
    - Confirm workers run as non-root (ps aux on worker host)
    - Confirm CPU/RAM limits enforced (docker inspect)
    - Confirm temp directories cleaned after job completion
```

### Disaster recovery drill

Pretend a media node has been destroyed. Run through:

```
[ ] Identify which streams were on the hypothetical node
[ ] Provision a new server (use RUNBOOK-add-media-node.md)
[ ] Install MediaMTX and configure from infrastructure code
[ ] Verify node registers with control plane
[ ] Verify new streams can be assigned to rebuilt node
[ ] Verify DVR segments are preserved in R2 (R2-archived segments safe)
[ ] Document: how long did rebuild take? What was missing from runbook?
```

### Secret rotation — full cycle

```
[ ] Rotate all secrets on the quarterly schedule:
    - R2 credentials
    - Database app role password
    - Redis auth token
    - Cloudflare scoped API tokens
    - MediaMTX node API tokens
    - Node registration tokens

[ ] Verify all services still work after rotation
[ ] Update secrets inventory
```

### Architecture threat model review

```
[ ] Has the architecture changed since last review?
[ ] Are any new attack surfaces introduced?
[ ] Have any mitigations become obsolete?
[ ] Are new P2 security controls ready to implement?
[ ] Update THREAT-MODEL.md if changes required
```

### Incident response drill

```
[ ] Simulate: "An R2 credential has been leaked to Git"
    Walk through the breach runbook steps (BREACH_RUNBOOK.md)
    Don't actually leak credentials — just verify everyone knows the steps.

[ ] Verify: everyone on the team knows how to reach the on-call rotation
[ ] Verify: on-call contact list is current
[ ] Verify: legal counsel contact is current
```

---

## Immediate response triggers

These require immediate action regardless of calendar:

```
TRIGGER                           IMMEDIATE ACTION
─────────────────────────────────────────────────────────────────
CISA KEV — affects your stack     → Emergency patch + monitor
RCE CVE in exposed component      → Emergency patch
MediaMTX/FFmpeg critical CVE      → Emergency patch + impact assessment
Suspected credential leak         → Rotate credential FIRST, then purge git
Confirmed data breach             → Execute BREACH_RUNBOOK.md
Cross-tenant data access report   → Contain immediately, investigate, notify
Failed backup > 24 hours          → Investigate, restore from last good backup
Disk > 90% on media node          → Emergency cleanup or expand capacity
Auth failure spike > 200/hour     → Investigate, consider IP blocks
Unexpected open port              → Block immediately, investigate
```

---

## Tools and automation setup

### Automated scanning pipeline (GitHub Actions)

```yaml
# .github/workflows/security.yml — runs on every PR and main push
jobs:
  cargo-audit:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cargo install cargo-audit
      - run: cargo audit

  npm-audit:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cd clippingtool-web && npm audit --audit-level high

  secret-scan:
    uses: github/secret-scanning@v1  # GitHub built-in

  trivy:
    uses: aquasecurity/trivy-action@master
    with:
      scan-type: 'fs'
      severity: 'CRITICAL,HIGH'
```

### Pre-commit secret scanning (developer machine)

```bash
pip install detect-secrets
cat > .git/hooks/pre-commit << 'EOF'
#!/bin/sh
detect-secrets scan --baseline .secrets.baseline
if [ $? -ne 0 ]; then
  echo "✗ Potential secrets detected. Run: detect-secrets audit .secrets.baseline"
  exit 1
fi
EOF
chmod +x .git/hooks/pre-commit
```

### CVE feed subscriptions

Subscribe to these notification channels:

- **MediaMTX**: Watch GitHub releases → https://github.com/bluenviron/mediamtx/releases
- **FFmpeg**: Subscribe to security list → https://ffmpeg.org/security.html
- **RustSec**: RSS feed → https://rustsec.org/feed.xml
- **CISA KEV**: RSS feed → https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json
- **Ubuntu USN**: → https://ubuntu.com/security/notices/rss.xml

---

## Security dashboard metrics (Prometheus / Grafana)

Configure alerts for these metrics:

| Metric | Warning threshold | Critical threshold |
|--------|------------------|--------------------|
| `auth_failures_per_minute` | > 20 | > 100 |
| `mediamtx_auth_failures_per_minute` | > 10 | > 50 |
| `disk_usage_percent{node="media-*"}` | > 80% | > 90% |
| `api_error_rate_5xx` | > 1% | > 5% |
| `backup_last_success_hours_ago` | > 25h | > 48h |
| `ffmpeg_job_failure_rate` | > 5% | > 20% |
| `r2_egress_bytes_per_hour` | > 10GB | > 50GB (abnormal) |

---

*This calendar should be reviewed and updated every quarter.*
*If a security event changes the required cadence for any item, update immediately.*
