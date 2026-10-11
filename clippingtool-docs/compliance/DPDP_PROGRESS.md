# DPDP Act Compliance Progress Log

**Act:** Digital Personal Data Protection Act, 2023 (India)
**Document owner:** Engineering / Legal
**Branch:** `compliance/dpdp`
**Last updated:** 2025-01-01
**Status:** 🟡 In Progress

**Companion files in this folder:**
- [`DATA-RETENTION-SCHEDULE.md`](DATA-RETENTION-SCHEDULE.md) — retention periods, sweeper logic, erasure flow
- [`SUB-PROCESSORS.md`](SUB-PROCESSORS.md) — third-party processor inventory and DPA status

---

## Decision log format

Each entry follows:
```
[DATE] OBLIGATION — STATUS — DECISION / NOTE
```

---

## §5 — Notice

**Obligation:** Data fiduciary must provide a notice at or before collection of personal data  
describing what data is collected, the purpose, and how to exercise rights.

| Date | Status | Decision |
|------|--------|----------|
| 2025-01-01 | ✅ Implemented | `/privacy` page created at `routes/(legal)/privacy/+page.svelte`. Covers: data collected, purpose, legal basis, third parties, retention, rights, grievance contact. |
| 2025-01-01 | ✅ Implemented | Privacy policy linked in app footer, consent banner, and Terms of Service. |

**Gaps / open items:**
- [ ] Legal review required before production launch
- [ ] Privacy policy URL must be configured in Supabase Auth (shown during sign-up flows)
- [ ] Confirm registered business name and postal address for §5 notice

---

## §6 — Consent

**Obligation:** Consent must be free, specific, informed, unconditional, unambiguous, and withdrawable
as easily as it was given.

| Date | Status | Decision |
|------|--------|----------|
| 2025-01-01 | ✅ Implemented | `ConsentBanner.svelte` — granular per-purpose toggles, all optional purposes default OFF |
| 2025-01-01 | ✅ Implemented | "Decline optional" button is equally prominent as "Save preferences" (§6(4)) |
| 2025-01-01 | ✅ Implemented | `consent_records` table with `withdrawn_at` soft-delete (§6(7) audit trail) |
| 2025-01-01 | ✅ Implemented | `POST /v1/consent/:org_id` — grant; `DELETE /v1/consent/:org_id/:purpose` — withdraw |
| 2025-01-01 | ✅ Implemented | `consent.ts` store — `localStorage` persistence + server-side sync architecture |
| 2025-01-01 | ✅ Implemented | migration `003_consent.sql` — `consent_records` table, RLS, audit trail |

**Purposes defined:**

| Purpose key | Label | Required? |
|-------------|-------|-----------|
| `platform_service` | Platform Service | Yes — not toggleable |
| `service_notifications` | Service Notifications | No — opt-in |
| `marketing_communications` | Marketing & Product Updates | No — opt-in |
| `analytics_improvement` | Product Analytics | No — opt-in |
| `third_party_integrations` | Third-Party Integrations | No — opt-in |

**Decision log:**
- `platform_service` is categorised as "required for contract performance" (§4(e)) — not a consent-based processing activity. It is shown as informational only with the toggle permanently on.
- All optional purposes default to `false` (opt-in, not opt-out). This is stricter than the minimum legal requirement but reduces compliance risk.

**Gaps / open items:**
- [ ] ConsentBanner re-show mechanism if new purposes are added (version bump in localStorage key)
- [ ] Server-side sync: after banner save, POST consented purposes to `/v1/consent/:orgId`
- [ ] `platform_service` consent record should be auto-inserted on account creation

---

## §7 — Purpose Limitation

**Obligation:** Personal data may be processed only for the purpose for which consent was obtained.

| Date | Status | Decision |
|------|--------|----------|
| 2025-01-01 | ✅ Architecture | Processing plane (FFmpeg workers) only processes video assets. No cross-purpose reuse. |
| 2025-01-01 | ✅ Architecture | Analytics events are gated on `analytics_improvement` consent flag (TODO: enforcement at runtime) |

**Gaps / open items:**
- [ ] Confirm no analytics events fire before consent check passes
- [ ] Document each data flow in a data-flow diagram

---

## §8 — Data Quality

**Obligation:** Data fiduciary must ensure personal data is accurate, complete, and up-to-date.

| Date | Status | Decision |
|------|--------|----------|
| 2025-01-01 | ✅ Architecture | `PATCH /v1/users/:id` endpoint available for profile corrections |
| 2025-01-01 | ✅ Implemented | Correction data right type in `data_rights_requests` table |

---

## §9 — Storage Limitation

**Obligation:** Personal data must not be retained beyond the period necessary for its purpose.

| Date | Status | Decision |
|------|--------|----------|
| 2025-01-01 | 🟡 Partial | Retention periods documented in Privacy Policy §4 |
| 2025-01-01 | ❌ Not implemented | Automated deletion jobs for expired assets/recordings not yet built |

**Gaps / open items:**
- [ ] Build scheduled job: delete video assets past retention window
- [ ] Build scheduled job: anonymise audit_logs after 2-year retention window
- [ ] Implement `DELETE /v1/accounts/me` — full account deletion flow

---

## §10 — Security

**Obligation:** Implement reasonable security safeguards.

| Date | Status | Decision |
|------|--------|----------|
| 2025-01-01 | ✅ Implemented | TLS 1.2+ enforced (Cloudflare edge + Vultr internal) |
| 2025-01-01 | ✅ Implemented | R2 presigned URLs: 15-minute TTL, server-generated only |
| 2025-01-01 | ✅ Implemented | PostgreSQL RLS on all tenant tables |
| 2025-01-01 | ✅ Implemented | Rate limiting: 300/min general, 10/min upload, 20/min export (Redis token bucket) |
| 2025-01-01 | ✅ Implemented | CORS allowlist: `ALLOWED_ORIGINS` env var, fail-closed |
| 2025-01-01 | ✅ Implemented | Security headers: HSTS, CSP, X-Frame-Options, Referrer-Policy |
| 2025-01-01 | ✅ Implemented | Structured logging: never logs tokens, keys, or emails |
| 2025-01-01 | ✅ Implemented | `BREACH_RUNBOOK.md` created at `clippingtool-docs/security/` |

---

## §11 — Grievance Redressal

**Obligation:** Data fiduciary must have a grievance mechanism and respond within a defined period.

| Date | Status | Decision |
|------|--------|----------|
| 2025-01-01 | ✅ Implemented | `grievance@clippingtool.com` email published in footer, privacy page, Terms |
| 2025-01-01 | ✅ Implemented | Data Rights form with `grievance` right type, 72-hour SLA documented |
| 2025-01-01 | ✅ Implemented | `data_rights_requests` table with status lifecycle tracking |

**Gaps / open items:**
- [ ] Set up `grievance@clippingtool.com` email inbox and auto-responder
- [ ] Build admin dashboard for ops team to manage and close requests
- [ ] Define escalation path to Data Protection Board (DPB) if unresolved

---

## §12–§16 — Data Principal Rights

| Right | §ref | Status | Implementation |
|-------|------|--------|----------------|
| Access | §12 | ✅ | `right_type = "access"` in data_rights_requests |
| Correction | §13 | ✅ | `right_type = "correction"` |
| Erasure | §13 | ✅ | `right_type = "erasure"` (72h SLA) |
| Portability | §13 | ✅ | `right_type = "portability"` |
| Grievance | §14 | ✅ | `right_type = "grievance"` (72h SLA) |

**Gaps / open items:**
- [ ] Erasure: build automated account deletion job triggered when request is marked `completed`
- [ ] Portability: build data export generator (JSON of user's data)
- [ ] Access: build automated data summary generator

---

## Third-party data processing inventory

| Third Party | Data Shared | Purpose | DPA Required? |
|-------------|-------------|---------|---------------|
| Supabase | Email, user ID, application DB | Auth + PostgreSQL (port 5432) | Yes — Supabase DPA |
| Cloudflare | Video files, clips, frontend requests | R2 storage + CDN + WAF | Yes — Cloudflare DPA |
| Upstash | Job payloads (user/org IDs, file keys) | Redis queue (TCP `rediss://`) | Yes — Upstash DPA |
| Vultr | All server data (Mumbai region) | Compute infrastructure (MVP) | Yes — Vultr DPA |
| YouTube | Live stream | Distribution (user-initiated) | Disclosed in Privacy Policy |
| Facebook | Live stream | Distribution (user-initiated) | Disclosed in Privacy Policy |

**Action items:**
- [ ] Execute Supabase Data Processing Agreement (available at supabase.com/privacy)
- [ ] Confirm Cloudflare DPA covers R2 and CDN
- [ ] Execute Upstash DPA
- [ ] Execute Vultr DPA (Mumbai region — confirm Indian data localisation requirements)
- [ ] Classify YouTube/Facebook as data processors or separate data fiduciaries

---

## Open compliance gaps summary

| Priority | Gap | Owner |
|----------|-----|-------|
| 🔴 High | Legal review of Privacy Policy before launch | Legal |
| 🔴 High | Set up `grievance@clippingtool.com` inbox | Ops |
| 🔴 High | Execute DPAs with Supabase, Cloudflare, Upstash, Vultr | Legal |
| 🟡 Medium | Automated asset/recording deletion jobs | Engineering |
| 🟡 Medium | Full account erasure flow | Engineering |
| 🟡 Medium | Consent re-prompt when new purposes added | Engineering |
| 🟡 Medium | Analytics gating on consent flag | Engineering |
| 🟢 Low | Data export (portability) generator | Engineering |
| 🟢 Low | DPB escalation runbook | Legal |
