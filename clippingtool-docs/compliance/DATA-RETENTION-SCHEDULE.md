# Data Retention Schedule

> **Document owner:** Engineering / Legal  
> **Regulation:** DPDP Act 2023 §9 (Storage Limitation)  
> **Last reviewed:** 2025  
> **Status:** 🟡 Periods documented; automated deletion jobs pending (see open items)

This schedule defines how long each data category is retained, what triggers deletion, and which system enforces it. Every period is a **maximum** — data must not be held longer. Shorter is acceptable for cost reasons; do not shorten without legal review for data that may be required for legal hold.

---

## 1. Video and media data

| Category | Default retention | Tenant-configurable? | Deletion trigger | Enforcement |
|---|---|---|---|---|
| Live DVR segments — local NVMe | 12 hours from segment `end_time` | No (hot-tier window is fixed) | Older than 12h **and** `uploaded_at` confirmed in `recording_segments` | Sweeper + EDGE-09 guard |
| Live DVR segments — R2 DVR bucket | `dvr_window_hours` (default 48h) | Yes — per tenant, per plan | `end_time < NOW() - dvr_window_hours`; sweeper deletes in batches; R2 lifecycle rule as safety net (set to `dvr_window_hours + 24h`, minimum 3 days) | Application sweeper (primary); R2 lifecycle (safety net) |
| Clips | Permanent until explicitly deleted | No (permanent by default) | Owner/admin deletes clip via API; tenant deletion; account erasure | API + scheduled hard-delete job |
| Thumbnails | Same as their parent clip | No | Deleted with clip | API + hard-delete job |
| Exported assets (reframed, watermarked) | Same as their parent clip | No | Deleted with clip | API + hard-delete job |
| Uploaded source video assets | Until deleted by user | No | User deletes asset; account erasure | API + hard-delete job |
| Publishing job artefacts (platform post URL, job status) | 90 days after job completion | No | Scheduled cleanup | Sweeper |

**Critical rules:**
1. A local DVR segment must **never** be deleted unless `recording_segments.uploaded_at IS NOT NULL` and the R2 object exists (EDGE-09). Verify etag/size before deleting.
2. The lifecycle rule on the DVR bucket must **only** be applied to the `clippingtool-dvr` bucket, never to `clippingtool-media` (clips bucket). Confirmed in `security/THREAT-MODEL.md` T34.

---

## 2. Account and user data

| Category | Default retention | Deletion trigger | Enforcement |
|---|---|---|---|
| User profile (name, email, role) | Duration of membership + 30 days after account deletion request processed | Erasure request or `DELETE /v1/accounts/me` | Scheduled hard-delete job (after 30-day grace) |
| Auth sessions and refresh tokens | 30-day rolling inactivity | Expiry or explicit logout | Auth provider (Supabase) |
| API keys | Until revoked | User revokes or account deleted | Immediate on revoke; hard-delete on account erasure |
| Audit logs (`audit_events`) | 2 years | Time-based; scheduled anonymisation (not deletion — anonymise user_id) | Scheduled job |
| Consent records (`consent_records`) | Duration of account + 2 years after closure | Account closure triggers anonymisation of PII fields | Scheduled job |
| Data rights requests (`data_rights_requests`) | 3 years (legal requirement for records of rights exercises) | Time-based cleanup | Scheduled job |

---

## 3. Operational and billing data

| Category | Default retention | Deletion trigger | Enforcement |
|---|---|---|---|
| Usage events (`stream_minute`, `clip_created`, etc.) | 13 months (billing cycle overlap) | Time-based; aggregated into billing summaries before deletion | Scheduled job |
| Billing records (invoices, payments) | 7 years (accounting law; consult lawyer for jurisdiction) | Time-based | Manual + scheduled job |
| Job queue records (Redis) | TTL set on job completion (e.g. 7 days for visibility) | TTL expiry | Redis TTL |
| Job records in PostgreSQL (`clip_jobs`, `publish_jobs`) | 90 days after completion | Scheduled cleanup | Sweeper |
| Node heartbeat history | 30 days | Rolling window | Sweeper |
| Webhook delivery logs | 30 days | Rolling window | Sweeper |

---

## 4. Security and infrastructure data

| Category | Default retention | Notes |
|---|---|---|
| PostgreSQL point-in-time backups | 7 days | Managed by Supabase; configurable |
| Application logs (structured, no PII) | 30 days | Rotate via log infrastructure |
| Security event logs (auth failures, permission denials) | 90 days | Retained longer for incident investigation |
| Database backups (manual snapshots) | 30 days | Stored encrypted; access restricted |

---

## 5. Account erasure flow (SEC-07 / DPDP §13)

When a user submits `DELETE /v1/accounts/me` or an erasure right request is approved:

```
Request received
  → Mark user record: deleted_at = NOW(), erasure_requested_at = NOW()
  → Immediately: revoke all active sessions and API keys
  → Within 72 hours (SLA):
      → Hard-delete R2 objects: org/<org-id>/ prefix (all assets, clips, thumbnails)
      → Delete recording_segments rows (and associated local/R2 DVR objects) for that org
      → Delete clip_jobs, publish_jobs, destinations, streams, channels rows
      → Anonymise audit_events: replace user_id with a hash, remove email
      → Anonymise consent_records: remove email/name fields, keep consent timestamps
      → Delete user profile row
      → Mark data_rights_request as completed
  → After 72 hours: confirm to user via email
```

**Do not delete:**
- Billing records (7-year legal hold)
- Data rights request record itself (3-year legal hold)
- Usage aggregates (no PII; keep for billing reconciliation)

---

## 6. DVR window change behaviour (EDGE-15)

| Change | What happens | UI must say |
|---|---|---|
| Tenant shortens `dvr_window_hours` (downgrade) | Sweeper immediately deletes footage older than the new window from both NVMe and R2 DVR bucket | "Reducing your DVR window will permanently delete footage outside the new window. This cannot be undone." |
| Tenant lengthens `dvr_window_hours` (upgrade) | No new footage is recovered. Window applies to new segments going forward. | "Extending your DVR window takes effect immediately for new footage. Past footage that was already deleted cannot be restored." |

---

## 7. Open items

| Priority | Item | Owner |
|---|---|---|
| 🔴 High | Build scheduled job: delete video assets past retention window | Engineering |
| 🔴 High | Build scheduled job: anonymise `audit_events` after 2-year window | Engineering |
| 🔴 High | Implement `DELETE /v1/accounts/me` full account erasure flow | Engineering |
| 🟡 Medium | Build automated account deletion job triggered on erasure request completion | Engineering |
| 🟡 Medium | Confirm 7-year billing record retention period with lawyer for India | Legal |
| 🟡 Medium | Confirm whether DVR footage (news content) triggers any legal hold obligation | Legal |
| 🟢 Low | Build data export (portability) generator for `GET /v1/accounts/me/export` | Engineering |
| 🟢 Low | Document legal hold policy for news content in target markets | Legal |
