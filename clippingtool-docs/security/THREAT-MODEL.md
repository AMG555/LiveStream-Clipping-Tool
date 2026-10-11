# Threat Model

This document identifies the attack surface of each component and the mitigations in place.
Updated whenever the architecture changes significantly.

---

## Trust boundaries

```
UNTRUSTED                    TRUSTED (internal network)
─────────────────────────────────────────────────────────
Browser clients
RTMP encoders                API server IPs
YouTube / Facebook           Media node IPs
Cloudflare edge      ─────►  Worker IPs
                             PostgreSQL
                             Redis
                             MediaMTX API (9997)
                             R2 (Cloudflare internal)
```

---

## Component threat analysis

### Control plane (Rust API)

| Threat | Vector | Mitigation |
|---|---|---|
| Authentication bypass | Forged JWT | RS256 asymmetric signing; `service_role` JWTs explicitly rejected |
| Cross-tenant data access | Missing organization_id check | Layer 1: auth_middleware; Layer 2: handler check; Layer 3: PostgreSQL RLS |
| SQL injection | User-controlled query params | SQLx compile-time parameterized queries only; no string interpolation |
| Brute force login | Repeated auth requests | Rate limit: 10 attempts/15min/IP via Cloudflare WAF + Supabase Auth adaptive lockout |
| Privilege escalation | Role manipulation | Role verified against DB membership on every sensitive operation |
| SSRF | Attacker-controlled URL in import/webhook/destination | SSRF guard in `infrastructure/security.rs`: private IP ranges blocked, scheme allowlist |
| Secrets exposure in logs | Structured log too verbose | `tracing` fields explicitly exclude sensitive values; log review in CI |
| DoS via large request body | Malicious upload | Body size limit enforced by Axum (`ContentLengthLimit`) |
| WebSocket/SSE abuse | Mass connection abuse | Per-IP connection limit + authentication required before upgrade |
| `service_role` JWT accepted | Supabase service key used by client | `auth_middleware` explicitly checks `role` claim and rejects `service_role` |

### Media plane (MediaMTX)

| Threat | Vector | Mitigation |
|---|---|---|
| Unauthorized RTMP publish | Guessing stream key | Stream keys are UUIDs (128-bit); MediaMTX validates key against control plane |
| MediaMTX API exposure | Attacker reaching port 9997 | ufw restricts 9997 to API server IPs only |
| Disk exhaustion | Malicious encoder sending indefinitely | DVR retention cleanup timer + disk usage alert threshold (85% → alert, 95% → stop recording) |
| RTMP credential interception | Unencrypted RTMP | RTMPS supported for encoders that support it; document as best practice |
| Segment access without authorization | Direct NVMe file access | NVMe is not network-mounted; only the media node process and authorized SSH have access |

### Processing plane (FFmpeg workers)

| Threat | Vector | Mitigation |
|---|---|---|
| Malicious job payload | Attacker-controlled job in Redis | Redis access restricted to API + worker IPs only; job payload validated with clippingtool-types |
| FFmpeg command injection | Job payload injecting shell metacharacters | FFmpeg invoked via `std::process::Command` with explicit argv (no shell interpolation) |
| Temp file exfiltration | Worker process reads another org's temp files | Temp dir per-job with UUID suffix; cleaned up after job completion |
| R2 credential theft | Worker process memory dump | R2 keys in env vars; not logged; rotatable |
| Resource exhaustion | Unlimited concurrent encodes | `MAX_CONCURRENT_TRANSCODE_JOBS` env var hard limit; Tokio semaphore in worker |

### Database (PostgreSQL)

| Threat | Vector | Mitigation |
|---|---|---|
| Cross-tenant data leak | SQL query missing WHERE org clause | RLS policies enforce tenant isolation at DB level regardless of application code |
| Credential theft | DATABASE_URL exposed | Env var only; not committed; rotatable; managed DB with IP allowlist |
| Audit log tampering | DELETE on audit_logs | audit_logs table: no DELETE permission granted to application role |
| Injection | Dynamic SQL construction | SQLx compile-time macros prevent string interpolation |

### R2 (Object storage)

| Threat | Vector | Mitigation |
|---|---|---|
| Cross-tenant object access | Guessing R2 key | Keys are UUID-based; bucket has no public access; all access via presigned URLs |
| Permanent credential exposure | Long-lived presigned URL | Presigned URL TTL: 15 minutes for downloads, 5 minutes for uploads |
| Bucket misconfiguration | Public bucket policy | R2 bucket policy: no public access; enforced by Cloudflare |
| CORS misconfiguration | Cross-origin upload bypass | R2 CORS policy: allow only `clippingtool.com` origin |
| Lifecycle rule deletes clips (T34) | Lifecycle rule misconfigured on clips bucket | Two separate buckets: `clippingtool-dvr` (lifecycle allowed) and `clippingtool-media` (no lifecycle, ever). Sweeper scoped by bucket prefix with dry-run mode |
| DVR segment deleted before R2 upload confirmed (T37) | Bug in sweeper or local cleanup | `uploaded_at` must be set and etag/size verified before deleting `local_path`; alert on upload lag |

### Publishing plane (OAuth tokens, platform delivery)

| Threat | Vector | Mitigation |
|---|---|---|
| Platform OAuth token stolen from DB (T31) | DB breach, log exposure | Envelope encryption (ADR-008); tokens never returned to frontend after submission; never logged; revoked on disconnect (PUB-06) |
| Unauthorized post to official account (T32) | Compromised user, insider error | Optional approval step with separate `publish.approve` permission (PUB-05); rate limits on publish jobs; per-tenant kill switch |
| Signed URL given to Instagram leaks (T33) | URL shared or too long-lived | Short-expiry single-purpose URL generated at publish time only; never logged; unguessable key |
| Node segment endpoint exposed (T35) | Internal endpoint accessed without auth | Private network only; short-lived tokens bound to tenant/stream/time range; request logging |
| Bandwidth exhaustion (T36) | Many full-quality viewers or monitor walls | Viewer cap per channel (STRM-07); per-node bandwidth alerts at 70%/90%; low-bitrate monitor stream option |
| Provisioning credentials leaked (T39) | Vultr API key in code or on a node | Least-privilege scoped key in secret manager; never on media nodes; spend alerts |

---

## Known accepted risks (with mitigations)

| Risk | Acceptance reason | Compensating control |
|---|---|---|
| RTMP is unencrypted by default | Most hardware encoders don't support RTMPS | RTMPS supported; documented as best practice; network-level encryption via VPN/Wireguard for enterprise customers |
| Single-region PostgreSQL | Multi-region is out of scope for MVP | PITR + daily snapshots; RTO < 30 minutes |
| No WAF on MediaMTX RTMP port | RTMP protocol is not HTTP; WAF doesn't apply | Port 1935 accessible only; DDoS mitigation via Cloudflare network-level |

---

## Out of scope (future)

- Hardware security module (HSM) for JWT private key storage
- mTLS between internal services (API ↔ MediaMTX, API ↔ Redis)
- SOC 2 audit
- Penetration testing engagement (planned before first enterprise customer)
- Dual ingest (MEDIA-13) for zero-loss DVR on node death (Growth)

## Related documents

| Document | Contents |
|---|---|
| [`SECURITY.md`](SECURITY.md) | Full STRIDE threat model with T1–T39, mitigations, and security checklist |
| [`P0-SECURITY-CHECKLIST.md`](P0-SECURITY-CHECKLIST.md) | Pre-launch gate: every item must be checked |
| [`../compliance/DATA-RETENTION-SCHEDULE.md`](../compliance/DATA-RETENTION-SCHEDULE.md) | Retention periods, DVR deletion rules, account erasure flow |
