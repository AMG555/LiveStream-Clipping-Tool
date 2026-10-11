# Sub-processors and Third-Party Data Processing

> **Document owner:** Engineering / Legal  
> **Regulation:** DPDP Act 2023 (India) — third-party processor inventory  
> **Last reviewed:** 2025  
> **Status:** 🟡 Inventory complete; DPAs not yet executed

A sub-processor is any third party that processes personal data on behalf of ClippingTool. Enterprise buyers operating under B2B contracts will require this list.

---

## Processor inventory

| Processor | Service | Data categories shared | Data location | DPA available? | DPA executed? |
|---|---|---|---|---|---|
| **Supabase** | PostgreSQL (managed), Auth (JWT, sessions) | User emails, user IDs, all application DB data | AWS `ap-south-1` (Mumbai) by default; confirm region setting | Yes — [supabase.com/privacy](https://supabase.com/privacy) | ❌ Not yet |
| **Cloudflare** | R2 object storage, CDN, WAF, Pages | Video files, clips, thumbnails, frontend requests, IP addresses | R2 default storage class — distributed; confirm region hint if required | Yes — Cloudflare DPA | ❌ Not yet |
| **Upstash** | Redis (job queues, rate limiting, caching) | Job payloads containing `user_id`, `org_id`, object keys | `ap-southeast-1` or closest region; confirm | Yes — [upstash.com/trust](https://upstash.com/trust) | ❌ Not yet |
| **Vultr** | Compute infrastructure (media nodes, API servers, workers) | All server-resident data: DVR video, credentials in env, logs | Mumbai region (`ewr` / `bom`) — confirm region code | Yes — Vultr DPA | ❌ Not yet |
| **Stripe** *(if chosen)* | Payment processing | Billing name, email, payment method (tokenised) | Stripe global infrastructure | Yes — Stripe DPA | ❌ Not yet |
| **Paddle** *(alternative)* | Payment processing | Same as Stripe | Paddle infrastructure | Yes — Paddle DPA | ❌ Not yet |

---

## Platform integrations (not sub-processors — separate data controllers)

These receive data at the user's explicit direction; they act as **independent data controllers**, not processors for ClippingTool. Disclose in Privacy Policy.

| Platform | Data sent | Purpose | Note |
|---|---|---|---|
| **YouTube / Google** | Clip video file, title, description, privacy setting, OAuth token | Publishing clips to user's YouTube channel | User-initiated; user owns YouTube account |
| **Meta (Facebook / Instagram)** | Clip via short-lived R2 signed URL (Instagram fetches it), post metadata | Publishing clips to user's FB Page / IG account | User-initiated; App Review required |
| **TikTok** | Clip file, post metadata | Publishing (Growth) | Not yet researched; treat as independent controller |
| **X (Twitter)** | Clip file, post metadata | Publishing (Growth) | Not yet researched |

**Important (Instagram):** Meta fetches the clip from a URL. Use a short-lived R2 signed URL at publish time only. Never log this URL. See T33 in `security/THREAT-MODEL.md`.

---

## Data localisation note (India / DPDP Act)

The DPDP Act 2023 does not currently impose data localisation requirements (unlike the earlier PDP Bill draft). However:
- Vultr Mumbai region is the compute location for the MVP — video data stays in India.
- Supabase should be configured to `ap-south-1` (Mumbai); confirm this is enforced.
- Cloudflare R2 does not yet offer region-specific storage for standard buckets. Confirm whether this is a requirement for pilot customers and document accordingly. **[VERIFY with legal counsel.]**
- Enterprise buyers may require India-only processing (ENT-01). The architecture supports this via region-aware placement; do not block it.

---

## DPA action items

| Priority | Action | Owner |
|---|---|---|
| 🔴 High | Execute Supabase DPA; confirm `ap-south-1` region | Legal / Engineering |
| 🔴 High | Execute Cloudflare DPA; confirm R2 data residency position | Legal |
| 🔴 High | Execute Upstash DPA; confirm Mumbai-region queue | Legal / Engineering |
| 🔴 High | Execute Vultr DPA; confirm Mumbai region for all MVP servers | Legal / Engineering |
| 🟡 Medium | Execute payment processor DPA (Stripe or Paddle) once provider is chosen | Legal |
| 🟡 Medium | Classify YouTube / Meta as independent controllers; update Privacy Policy sub-processors clause | Legal |
| 🟢 Low | Research TikTok and X for future publishing (PUB-09) | Engineering |
| 🟢 Low | Confirm no R2 localisation gap for pilot broadcasters | Legal |

---

## Sub-processor change policy

- Engineering must notify Legal before adding a new sub-processor that processes personal data.
- Add the new processor to this file **before** deploying code that sends data to it.
- Enterprise customers on data processing agreements must be notified of sub-processor changes; define notice period in the MSA template.
