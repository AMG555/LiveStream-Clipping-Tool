# P0 Security Checklist — Pre-Launch Gate

**Classification:** INTERNAL  
**Purpose:** Must be 100% complete before real customer traffic is accepted.  
**Owner:** Engineering Lead  
**Based on:** OWASP ASVS 5.0 · OWASP API Security Top 10

> This checklist is a gate, not a guideline. No customer traffic until every P0 item is checked.
> P1/P2 items are tracked separately and completed iteratively after launch.

---

## AUTH — Authentication

- [ ] MFA enabled and enforced for all Owner and Admin roles
- [ ] Supabase Auth JWKS cache initializes at startup; API refuses to start without it
- [ ] `auth_middleware` rejects `service_role` JWTs explicitly (not just via audience check)
- [ ] `AUTH_DEV_BYPASS=true` causes startup failure in release builds (`#[cfg(not(debug_assertions))]`)
- [ ] Password reset flow is rate-limited (Supabase Auth managed)
- [ ] Email verification required before first login
- [ ] JWT lifetime is appropriately short (≤1 hour for access tokens)
- [ ] Session invalidation works — disabling a user in Supabase Auth blocks all subsequent requests
- [ ] Authentication events are written to `audit_logs`

---

## MULTI-TENANCY — Tenant Isolation

- [ ] Every tenant-owned table has `organization_id` column
- [ ] RLS policies exist and are enabled on ALL tenant tables (verify with `pg_policies`)
- [ ] Application-level authorization check on EVERY handler (not just authentication)
- [ ] `SUPERUSER_DATABASE_URL` uses port 5432 (session mode) — NEVER port 6543
- [ ] `DATABASE_URL` uses port 5432 (session mode) — NEVER port 6543
- [ ] Cross-tenant test: authenticated user from Tenant A cannot access Tenant B's resources
- [ ] Cross-tenant test: object ID manipulation (IDOR) returns 403/404, not 200
- [ ] Audit logs are tenant-scoped and immutable (no DELETE permission for app role)

---

## API — Application Security

- [ ] All user-controlled string inputs are validated (type, length, format, character set)
- [ ] All URL inputs pass through SSRF guard in `infrastructure/security.rs`
- [ ] All database queries use SQLx parameterized macros — zero string interpolation
- [ ] Request body size limits enforced (Axum `ContentLengthLimit`)
- [ ] CORS restricted to explicit origin allowlist — `Access-Control-Allow-Origin: *` never used
- [ ] Security headers set on every response:
  - `Strict-Transport-Security: max-age=31536000; includeSubDomains`
  - `X-Content-Type-Options: nosniff`
  - `X-Frame-Options: DENY`
  - `Referrer-Policy: strict-origin-when-cross-origin`
  - `Permissions-Policy: geolocation=(), microphone=(), camera=()`
- [ ] Application-level rate limiting on clip creation, stream creation, auth endpoints
- [ ] Cloudflare WAF rate limiting configured for API and auth routes
- [ ] Webhook signature verification implemented (Stripe, etc.)
- [ ] Idempotency keys implemented for publishing jobs and payments
- [ ] No `panic!` / `unwrap()` on user-controlled input paths in production code

---

## MEDIA — MediaMTX Security

- [ ] Anonymous publish disabled (no stream without valid stream key)
- [ ] Anonymous read disabled for private streams
- [ ] MediaMTX API port (9997) blocked from Internet (firewall: allow only API server IPs)
- [ ] MediaMTX metrics endpoint restricted (not public)
- [ ] MediaMTX pprof endpoint restricted (not public)
- [ ] Per-stream unique publish credentials (UUID stream keys)
- [ ] Stream key rotation works and immediately invalidates old key
- [ ] MediaMTX authentication validated against control plane on each publish
- [ ] Stream quotas enforced (max concurrent streams per tenant/plan)
- [ ] DVR disk usage alerts configured (>80% → warning, >90% → critical)

---

## FFMPEG — Processing Security

- [ ] FFmpeg workers run as non-root user (`ffmpeg` or equivalent)
- [ ] No `--privileged` Docker flag on FFmpeg containers
- [ ] Docker socket NOT mounted into FFmpeg containers
- [ ] CPU limit enforced (container cgroup or `cpulimit`)
- [ ] RAM limit enforced (container cgroup or `--memory`)
- [ ] Execution timeout: jobs killed after `MAX_JOB_DURATION_SECS`
- [ ] Output file size limit enforced: `MAX_OUTPUT_SIZE_BYTES`
- [ ] Per-job temporary directory with UUID suffix, cleaned after completion
- [ ] FFmpeg invocation uses `std::process::Command` with explicit argv — no shell
- [ ] Network restricted: FFmpeg containers can reach R2 and Redis only
- [ ] FFmpeg version is current supported release with no known critical CVEs

---

## STORAGE — R2 and NVMe

- [ ] R2 bucket has NO public access policy
- [ ] All R2 access is via presigned URLs only (download: 15 min TTL, upload: 5 min TTL)
- [ ] R2 object keys use opaque UUIDs: `org/{uuid}/clips/{uuid}/original.mp4`
- [ ] R2 CORS policy restricts to `clippingtool.com` origin only
- [ ] R2 credentials are scoped (not global Cloudflare account credentials)
- [ ] NVMe DVR data is not network-mounted or externally accessible
- [ ] Tenant authorization verified before generating any presigned URL
- [ ] Tenant cannot generate presigned URLs for another tenant's objects
- [ ] Two R2 buckets exist: `clippingtool-dvr` (lifecycle rule allowed) and `clippingtool-media` (no lifecycle rule, ever) — T34
- [ ] DVR sweeper only deletes local segment files when `uploaded_at IS NOT NULL` and etag/size verified — T37, EDGE-09
- [ ] Node's internal segment-serving endpoint is private-network-only with short-lived token auth — T35
- [ ] Segment-upload lag and failure alerts are configured (p95 lag > 60 s → alert) — OPS-02
- [ ] Per-node monthly bandwidth tracked; alerts at 70% and 90% of 6 TB allowance — OPS-08, T36

---

## PUBLISHING — Platform OAuth and Editorial Safety

> Required before Pilot launch (PUB-01 onwards), not MVP.

- [ ] Platform OAuth tokens encrypted at rest (envelope encryption, ADR-008); never returned to frontend
- [ ] OAuth tokens never appear in logs, error messages, or API responses — T31
- [ ] OAuth token revocation and DB deletion works on platform disconnect (PUB-06)
- [ ] Minimal OAuth scopes requested per platform — T31
- [ ] Optional approval step (`publish.approve` separate from `publish.create`) tested — T32, PUB-05
- [ ] Publish audit trail records: who created, who approved, when, which clip, which account — NEWS-06
- [ ] Per-tenant publishing kill switch works instantly — T32
- [ ] Signed URLs given to platforms (e.g. Instagram fetch) are short-lived, single-purpose, never logged — T33, SEC-11
- [ ] Vultr API key for node provisioning: least-privilege, in secret manager, never on media nodes, spend alerts — T39

---

## SECRETS — Secret Management

- [ ] Zero secrets committed to any Git repository
- [ ] `.env.example` files contain only empty placeholders (no real values)
- [ ] `SUPABASE_SERVICE_ROLE_KEY` is server-side only — never in browser code
- [ ] Production secrets stored in a secrets manager (not plaintext in server files)
- [ ] Cloudflare API tokens are scoped (not global account token)
- [ ] Each service has only the credentials it needs (least privilege)
- [ ] OAuth tokens for social destinations are encrypted at rest (ADR-008)
- [ ] Secret rotation procedure documented and tested at least once

---

## SERVERS — Infrastructure Security

- [ ] Firewall configured on every server:
  - MediaMTX: only 1935, 8888, 22 (SSH from allowed IPs) public
  - API servers: only 443 (via Cloudflare) public
  - Workers: no public ports
  - DB/Redis: no public ports
- [ ] SSH: `PasswordAuthentication no` on all servers
- [ ] SSH: `PermitRootLogin no` on all servers
- [ ] SSH: key-based authentication only
- [ ] Automatic security updates enabled (unattended-upgrades or equivalent)
- [ ] Disk usage monitoring and alerting configured
- [ ] All servers accessible via inventory (no "shadow" servers)

---

## DATABASE — PostgreSQL Security

- [ ] Database uses TLS for all connections
- [ ] Application role (`clippingtool_app`) has least-privilege permissions
- [ ] Superuser not used for normal application queries
- [ ] RLS enabled on all tenant tables
- [ ] Automated daily backups enabled
- [ ] PITR enabled (Supabase Pro includes PITR)
- [ ] Backup restore tested successfully at least once
- [ ] Database port not publicly accessible

---

## COMPLIANCE / GOVERNANCE

- [ ] `audit_logs` table populated for all security-relevant operations
- [ ] Log retention policy defined and implemented
- [ ] No secrets logged (verified via log review)
- [ ] Incident response procedure reviewed by all team members
- [ ] Backup restore procedure documented and tested
- [ ] Data deletion procedure documented (for DPDP Act compliance)
- [ ] Asset inventory maintained (see `ASSET-INVENTORY.md`)

---

## AUTHORIZATION TESTS — Must pass before launch

These tests must be implemented as automated tests (not manual-only):

```
✓ Tenant A can access Tenant A stream
✓ Tenant A cannot access Tenant B stream (returns 403 or 404)
✓ Tenant A can access own clip
✓ Tenant A cannot access Tenant B clip
✓ Editor can create clip
✓ Viewer cannot create clip (returns 403)
✓ Admin can delete stream
✓ Editor cannot delete organization
✓ Expired JWT is rejected (returns 401)
✓ Revoked/disabled user JWT is rejected
✓ service_role JWT is rejected (returns 401)
✓ alg:none JWT is rejected (returns 401)
✓ Wrong audience JWT is rejected (returns 401)
✓ IDOR test: changing clip_id in URL to another tenant's clip → 403/404
✓ SSRF test: URL pointing to 127.0.0.1 → 400 Bad Request
✓ SSRF test: URL pointing to 169.254.169.254 → 400 Bad Request
✓ Oversized request body → 413 Request Entity Too Large
```

---

## Sign-off

| Area | Reviewer | Date | Status |
|------|----------|------|--------|
| Auth + Session | | | [ ] PASS |
| Multi-tenancy | | | [ ] PASS |
| API Security | | | [ ] PASS |
| MediaMTX | | | [ ] PASS |
| FFmpeg Sandbox | | | [ ] PASS |
| Storage / R2 | | | [ ] PASS |
| Secrets | | | [ ] PASS |
| Servers | | | [ ] PASS |
| Database | | | [ ] PASS |
| Authorization Tests | | | [ ] PASS |

**All rows must show PASS before onboarding real customer traffic.**
