# Compliance — Overview

This folder tracks ClippingTool's compliance obligations for its target markets.

**Current primary obligation:** India — Digital Personal Data Protection Act, 2023 (DPDP Act).  
**Product context:** SaaS for 24/7 news channels. Data processed includes broadcaster credentials, user accounts, video assets, and editorial metadata. Channels are hosted on Vultr Mumbai (India region).

---

## Folder index

| File | Contents |
|---|---|
| [`DPDP_PROGRESS.md`](DPDP_PROGRESS.md) | Section-by-section implementation log for the DPDP Act, 2023 |
| [`DATA-RETENTION-SCHEDULE.md`](DATA-RETENTION-SCHEDULE.md) | Retention periods for every data category; sweeper and deletion logic |
| [`SUB-PROCESSORS.md`](SUB-PROCESSORS.md) | Third-party data processors, data shared, and DPA status |

---

## Compliance posture

| Obligation | Regulation | Status |
|---|---|---|
| Notice at collection | DPDP §5 | ✅ Implemented |
| Granular consent | DPDP §6 | ✅ Implemented |
| Purpose limitation | DPDP §7 | 🟡 Architecture done; runtime enforcement pending |
| Data quality | DPDP §8 | ✅ Implemented |
| Storage limitation | DPDP §9 | 🟡 Periods documented; automated deletion jobs pending |
| Security safeguards | DPDP §10 | ✅ Implemented |
| Grievance redressal | DPDP §11 | ✅ Implemented; inbox setup pending |
| Data principal rights (access, correction, erasure, portability) | DPDP §12–§16 | 🟡 Rights tracked; automation pending |

---

## Launch gate

Every item tagged **MVP** in `DPDP_PROGRESS.md` section 3 (security checklist) and every 🔴 High item in the open gaps summary must be resolved before any public launch.

**Minimum before launch:**
- [ ] Legal review of Privacy Policy
- [ ] `grievance@clippingtool.com` inbox active with auto-responder
- [ ] DPAs executed with Supabase, Cloudflare, Upstash, Vultr
- [ ] Automated asset/recording deletion jobs running
- [ ] Full account erasure (`DELETE /v1/accounts/me`) functional

---

## Scope notes

- **Video content itself** (news footage) is not personal data under the DPDP Act unless it identifies individuals. Treat with care regardless.
- **Faces and voices** in live streams or clips may constitute biometric data. Do not run face recognition or voice identification without legal review.
- **Enterprise buyers** will ask for region control (India, EU, US), dedicated tenancy, and audit logs. Design decisions must not block these (ENT-01 to ENT-04 in `USER_STORIES.md`).
- **Not legal advice.** Consult a lawyer for specific jurisdictions and obligations.
