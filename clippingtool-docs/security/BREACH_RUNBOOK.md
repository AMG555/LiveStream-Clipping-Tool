# Breach Notification Runbook

**Classification:** CONFIDENTIAL — INTERNAL USE ONLY  
**Document owner:** CTO / Legal / Engineering Lead  
**Reviewed:** 2025-01-01  
**Regulatory basis:** DPDP Act, 2023 §8(6), §8(7) — mandatory breach notification

---

## Purpose

This runbook defines the **mandatory procedure** for responding to a personal data breach
at ClippingTool. It must be followed in sequence. Every action must be timestamped and
recorded in the incident log.

The DPDP Act, 2023 requires:

- **§8(6):** Data fiduciary must notify the Data Protection Board (DPB) in prescribed form
  and manner when a breach is likely to affect the rights of data principals.
- **§8(7):** DPB may direct ClippingTool to notify affected data principals.
- **72-hour target:** While the Act does not specify an exact window, industry standard and
  DPB guidance targets 72 hours for DPB notification. We adopt this as our SLA.

---

## Breach Severity Classification

| Severity | Description | Example |
|----------|-------------|---------|
| **P0 — Critical** | Confirmed exfiltration of PII affecting ≥1 data principal | Database dump leaked; R2 bucket publicly exposed |
| **P1 — High** | Suspected breach; likely PII exposure; attack in progress | Ongoing SQL injection; suspected credential theft |
| **P2 — Medium** | Potential breach; no confirmed PII exposure | Unusual access pattern; failed intrusion attempt |
| **P3 — Low** | Security event; no PII involved | DDoS, bot traffic, brute-force login attempts |

**This runbook applies to P0 and P1 incidents.**  
P2/P3 incidents follow the standard `RUNBOOK-incident-response.md`.

---

## Roles and Responsibilities

| Role | Responsibility |
|------|---------------|
| **Incident Commander (IC)** | CTO or senior-most available engineer. Coordinates response. |
| **Technical Lead** | Leads containment and forensic analysis. |
| **Legal / DPO** | Assesses notification obligations. Drafts Board and user notices. |
| **Communications Lead** | Manages external and internal communications. |
| **Operations** | Executes infrastructure-level isolation and recovery. |

---

## Phase 1: Detection and Triage (0–2 hours)

### Step 1.1 — Detect and Confirm

- [ ] Receive alert from monitoring system, security tool, or user report.
- [ ] Record: **Detection time (T₀)** — ISO-8601 timestamp in incident log.
- [ ] Assign Incident Commander (IC).
- [ ] IC creates a private incident channel (e.g. `#breach-YYYY-MM-DD`).
- [ ] Determine if this is a suspected vs confirmed breach.
- [ ] Classify severity: P0 / P1.

**Evidence collection checklist:**
- [ ] Capture relevant logs from `tracing` structured log output
- [ ] Export `audit_logs` table records for the affected time window
- [ ] Capture Cloudflare WAF/access logs
- [ ] Capture Redis access logs if relevant
- [ ] Screenshot all monitoring dashboards at time of detection
- [ ] Do NOT modify any logs — preserve forensic integrity

### Step 1.2 — Initial Assessment

Determine:
- [ ] What personal data was or may have been accessed?
- [ ] Which tenants/organizations are affected?
- [ ] How many data principals are potentially affected?
- [ ] What is the attack vector?
- [ ] Is the breach ongoing?

Record all answers in the incident log. **Do not speculate — document what is known vs unknown.**

---

## Phase 2: Containment (0–4 hours)

### Step 2.1 — Stop the Breach

- [ ] If credentials were compromised: rotate ALL affected secrets immediately
  - `SUPABASE_SERVICE_ROLE_KEY` — rotate in Supabase Dashboard → Project Settings → API, redeploy API
  - `R2_ACCESS_KEY_ID` / `R2_SECRET_ACCESS_KEY` — rotate in Cloudflare dashboard, redeploy API
  - `DATABASE_URL` password — rotate in Supabase Dashboard → Database → Reset password, redeploy API
  - `REDIS_URL` — rotate auth token in Upstash dashboard, redeploy API
  - `MEDIAMTX_API_TOKEN` — regenerate, update all media nodes
- [ ] If a database vulnerability: apply immediate patch or take DB offline if necessary
- [ ] If R2 bucket misconfiguration: correct bucket policy immediately, audit all presigned URLs
- [ ] If API endpoint compromised: take endpoint offline or rate-limit aggressively
- [ ] Invalidate all active sessions if account takeover is suspected (via Supabase Auth dashboard)

### Step 2.2 — Preserve Evidence

- [ ] Snapshot database state before any cleanup
- [ ] Export and archive affected log ranges to secure, isolated storage
- [ ] Document all actions taken with timestamps

### Step 2.3 — Notify Internal Stakeholders

- [ ] CEO / CTO (if not IC)
- [ ] Legal counsel
- [ ] All team members on a need-to-know basis

**Do not post in public or customer-visible channels until legal review is complete.**

---

## Phase 3: Assessment (4–24 hours)

### Step 3.1 — Scope Analysis

- [ ] Identify every affected `organization_id`
- [ ] Identify every affected `user_id` and their email addresses
- [ ] Identify which categories of personal data were affected (see data inventory below)
- [ ] Determine the likely consequence to data principals (low / medium / high risk)

**Personal data categories inventory:**

| Category | Table(s) | Sensitivity |
|----------|----------|-------------|
| Email addresses | `users` | High |
| Display names | `users` | Medium |
| IP addresses (consent) | `consent_records` | High |
| Video content | R2 `org/<id>/assets/` | Depends on content |
| Stream credentials | `stream_credentials` | Critical |
| Destination credentials | `destination_credentials` | Critical |
| Audit logs | `audit_logs` | Medium |
| Data rights requests | `data_rights_requests` | High |

### Step 3.2 — Legal Assessment

Legal counsel to determine:
- [ ] Does this breach trigger DPB notification under §8(6)?
- [ ] Which data principals must be individually notified (per DPB direction §8(7))?
- [ ] Are there any cross-border notification obligations?
- [ ] What is the regulatory exposure?

---

## Phase 4: Board Notification (target: within 72 hours of T₀)

### Step 4.1 — DPB Notification Template

**Submit via the Data Protection Board's designated portal/form.**  
Until the portal is live, send to the DPB email published in the official gazette.

```
PERSONAL DATA BREACH NOTIFICATION
Data Fiduciary: ClippingTool
Date/Time of Breach (approximate): [ISO-8601]
Date/Time of Discovery: [ISO-8601]
Date/Time of This Notice: [ISO-8601]

1. NATURE OF THE BREACH
[Describe: what happened, how it was discovered, what data was affected]

2. CATEGORIES AND APPROXIMATE NUMBER OF DATA PRINCIPALS AFFECTED
[e.g. "Email addresses of approximately N users in X organisations"]

3. CATEGORIES AND APPROXIMATE VOLUME OF PERSONAL DATA RECORDS AFFECTED
[e.g. "N user records including email, display name, and session metadata"]

4. LIKELY CONSEQUENCES
[Describe risk to data principals: identity theft, account takeover, etc.]

5. MEASURES TAKEN / PROPOSED
[Describe: containment steps taken, credentials rotated, patches applied, etc.]

6. CONTACT DETAILS
Name: [Grievance Officer / Legal contact name]
Email: grievance@clippingtool.com
Phone: [Contact number]
```

### Step 4.2 — Internal Approval

Before submitting to DPB:
- [ ] Legal counsel review
- [ ] CEO sign-off
- [ ] IC review for technical accuracy

---

## Phase 5: User Notification (per DPB direction or proactive if high risk)

### Step 5.1 — User Notification Template

**Send via email to all affected data principals.**

```
Subject: Important Security Notice — ClippingTool

Dear [Name],

We are writing to inform you of a security incident that may have affected
your personal data on ClippingTool.

WHAT HAPPENED
On [date], we detected [brief description of breach]. We immediately took
steps to contain the incident and began a thorough investigation.

WHAT INFORMATION WAS AFFECTED
[Specify: e.g. "email address", "display name". Be specific but not alarming.]

WHAT WE HAVE DONE
- [Specific action, e.g. "Rotated all access credentials"]
- [Specific action, e.g. "Patched the vulnerability"]
- [Specific action, e.g. "Invalidated all active sessions"]

WHAT YOU SHOULD DO
1. Change your password on any service where you used the same password.
2. Enable multi-factor authentication on your ClippingTool account.
3. Be vigilant for phishing emails pretending to be from ClippingTool.

YOUR RIGHTS
Under the Digital Personal Data Protection Act, 2023, you have the right to:
- Access the personal data we hold about you
- Request correction or erasure
- File a grievance

Exercise these rights at: https://app.clippingtool.com/data-rights
Or contact our Grievance Officer: grievance@clippingtool.com

We sincerely apologise for this incident. We are committed to protecting
your personal data and are taking all necessary steps to prevent recurrence.

Sincerely,
[Name]
Chief Technology Officer
ClippingTool
```

### Step 5.2 — Notification Delivery

- [ ] Export list of affected email addresses from `users` table
- [ ] Send via transactional email provider (not marketing lists)
- [ ] Record: number of notifications sent, timestamp, delivery rate
- [ ] Retain copy of notification for regulatory record (minimum 3 years)
- [ ] Post a notice in the app on next login for affected users

---

## Phase 6: Recovery and Post-Incident Review

### Step 6.1 — Recovery

- [ ] Verify the vulnerability has been fully remediated
- [ ] Restore any affected services from clean backups
- [ ] Confirm all rotated credentials are deployed and working
- [ ] Run full security scan post-recovery
- [ ] Re-enable any services taken offline during containment

### Step 6.2 — Post-Incident Review (within 2 weeks)

- [ ] Root cause analysis (5 Whys or equivalent)
- [ ] Timeline reconstruction from detection to resolution
- [ ] What went well / what failed in the response
- [ ] Security control improvements identified
- [ ] Architecture changes required
- [ ] Training requirements identified

### Step 6.3 — Documentation

- [ ] Finalise incident report (stored in `clippingtool-docs/security/incidents/`)
- [ ] Update `DPDP_PROGRESS.md` with breach event and resolution
- [ ] Update threat model if new attack vectors were identified
- [ ] File final DPB report if required

---

## Quick Reference — Key Contacts

| Role | Contact |
|------|---------|
| Grievance Officer | grievance@clippingtool.com |
| Engineering on-call | [PagerDuty / on-call rotation — fill before launch] |
| Legal counsel | [Fill before launch] |
| Cloudflare support | https://support.cloudflare.com (for R2/WAF incidents) |
| Vultr support | https://www.vultr.com/support/ (for server/infrastructure incidents) |
| Supabase support | https://supabase.com/support (for auth/DB incidents) |
| Data Protection Board (India) | [Official DPB contact — publish when portal launches] |

---

## Regulatory Deadlines Summary

| Obligation | Deadline | Source |
|------------|----------|--------|
| DPB notification | 72 hours from confirmed breach | DPDP Act §8(6) + DPB guidance |
| User notification | Per DPB direction (or proactive if high risk) | DPDP Act §8(7) |
| Incident report archive | Minimum 3 years | Internal policy |

---

*This document must be reviewed annually and after any security incident. It must not be shared publicly.*
