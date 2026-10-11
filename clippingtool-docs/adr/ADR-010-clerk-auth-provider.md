# ADR-010: Clerk as Managed Auth Provider

**Status:** Superseded by [ADR-016](ADR-016-supabase-auth-migration.md)
**Date:** 2024-01-01
**Deciders:** Platform Engineering, Product
**Supersedes:** N/A (replaces the self-implemented JWT auth approach implied in the original design)
**Tags:** auth, security, clerk, third-party, superseded

---

## Context

The original design included `argon2` and `jsonwebtoken` in `Cargo.toml` with the intent to
implement auth natively in the Rust API (password hashing, JWT issuance, refresh token rotation,
email verification, password reset, brute-force protection, rate limiting, MFA, and later SSO).

This is technically correct but creates a permanent ownership problem:

- Auth security is a full-time specialty, not a feature
- Every auth component (password reset flows, token rotation, session invalidation, brute-force
  protection) requires ongoing maintenance and security review
- SOC 2 auditors ask "show me your auth security controls" — a self-built implementation requires
  the team to answer every question; a SOC 2-certified provider shifts that burden
- Phase 6 features (SSO SAML/OIDC, SCIM) are months of engineering on top of the base auth work

The question evaluated: **is auth a core competency or undifferentiated infrastructure?**

ClippingTool's competitive moat is live video ingest, near-instant clipping, multi-tenant
isolation, and distribution. Auth is undifferentiated infrastructure. The correct answer is to
delegate it.

---

## Decision

Use **Clerk** as the managed auth provider.

Clerk handles:
- Email/password registration and login
- Email verification and password reset
- OAuth social login (Google, GitHub, etc.)
- MFA (TOTP authenticator apps)
- Session management and refresh token rotation
- Brute-force / credential-stuffing protection
- Pre-built UI components (SvelteKit SDK)
- Organization and membership model (matches ClippingTool's model)
- SOC 2 Type II certification (Clerk carries this, not ClippingTool)
- Enterprise SSO (SAML/OIDC) on the Enterprise plan

ClippingTool's Rust API:
- Validates Clerk-issued JWTs **locally** using Clerk's JWKS endpoint (cached)
- Extracts `sub` (Clerk user ID) and `org_id` from the JWT claims
- Owns all application data (streams, clips, organizations, roles) in PostgreSQL
- Never calls Clerk on the hot request path — only on JWT validation (local) and user sync (webhook)

---

## Integration architecture

```
Browser
  │
  ├── Login/Register → Clerk hosted UI or @clerk/clerk-js components
  │                         │
  │                    Clerk issues signed JWT (RS256)
  │                         │
  │◄────────────── JWT returned to browser
  │
  │  Every subsequent API call:
  │  Authorization: Bearer <clerk_jwt>
  │
  ▼
Rust API (Axum middleware)
  │
  ├── Decode JWT header → get kid (key ID)
  ├── Fetch JWKS from Clerk (cached in memory, refreshed on unknown kid)
  ├── Verify RS256 signature against matching JWK
  ├── Validate claims: iss, aud, exp, nbf
  ├── Extract: sub (clerk_user_id), email, org_id, org_role
  │
  └── Load/upsert user row in PostgreSQL by clerk_user_id
        └── Inject into request as AuthUser
```

Zero Clerk API calls on the hot path. JWKS is fetched once and cached.

---

## What changes in the codebase

### Removed
- `argon2` from `Cargo.toml` — Clerk owns password hashing
- `JWT_PRIVATE_KEY_PEM` and `JWT_PUBLIC_KEY_PEM` from config — Clerk owns JWT issuance
- `JWT_EXPIRY_SECS` from config — Clerk owns token lifetime

### Added
- `CLERK_PUBLISHABLE_KEY` — frontend public key
- `CLERK_SECRET_KEY` — server-side Clerk API calls (user sync, webhook verification)
- `CLERK_JWKS_URL` — JWKS endpoint for local JWT validation
- `CLERK_WEBHOOK_SECRET` — Svix webhook signature verification
- `CLERK_AUDIENCE` — expected `aud` claim in JWTs

### Auth module responsibility shift
| Before | After |
|--------|-------|
| Issue JWTs | Validate Clerk JWTs |
| Hash passwords | — (Clerk) |
| Manage refresh tokens | — (Clerk) |
| Email verification | — (Clerk) |
| Password reset | — (Clerk) |
| Brute-force protection | — (Clerk) |
| MFA | — (Clerk) |
| User sync | Clerk webhook → upsert `users` table |

### `users` table addition
```sql
ALTER TABLE users ADD COLUMN clerk_user_id TEXT UNIQUE NOT NULL;
-- Remove: password_hash column (no longer stored)
```

---

## User sync strategy

Clerk webhooks notify ClippingTool when user events occur:

```
Clerk event: user.created    → INSERT into users (clerk_user_id, email, display_name)
Clerk event: user.updated    → UPDATE users SET email, display_name WHERE clerk_user_id
Clerk event: user.deleted    → UPDATE users SET status = 'deactivated'
```

Webhooks are verified using Svix signature validation (Clerk uses Svix for webhook delivery).

Just-in-time fallback: if a valid JWT arrives for a `clerk_user_id` not yet in the DB (webhook
delivery lag), the middleware creates the user row from JWT claims before proceeding.

---

## Local development

Clerk provides a development-mode publishable key (`pk_test_...`) that works without a production
account. The development JWT secret is available in the Clerk dashboard.

For fully offline development (no Clerk account yet), a `CLERK_DEV_BYPASS=true` env var enables
a development-only bypass that accepts a hardcoded test JWT. This bypass is **compile-time
disabled** in `release` builds.

---

## Pricing

| Tier | MAU | Cost |
|------|-----|------|
| Free | 10,000 | $0/mo |
| Pro | 10,000 included | $25/mo, then $0.02/MAU |
| Enterprise | Custom | Custom (SSO, SCIM, SLA) |

At 10,000 MAU the cost is $0. At 50,000 MAU the cost is ~$825/mo — at that scale, monthly
revenue should comfortably cover it.

---

## Migration path away from Clerk (if needed)

Because Clerk issues standard RS256 JWTs and ClippingTool's PostgreSQL owns all application
data, migration to a self-hosted solution or WorkOS requires:

1. Export user identities from Clerk (email, metadata)
2. Import into new auth provider or self-hosted implementation
3. Change `CLERK_JWKS_URL` to new JWKS endpoint
4. Update `clerk_user_id` column to new provider's user IDs

Estimated effort: 1–2 days. No streaming, clipping, or media infrastructure changes required.

---

## Consequences

### Positive
- Zero auth security maintenance burden on the engineering team
- SOC 2 Type II auth controls carried by Clerk
- Pre-built SvelteKit UI components (login, register, org switcher, user profile)
- MFA, OAuth, email verification out of the box — no build time
- Enterprise SSO available on Enterprise plan when deals require it
- Engineering time redirected to live video, clipping, and distribution features

### Negative
- $25/mo once past free tier (negligible)
- Vendor dependency on Clerk for user authentication (mitigated: standard JWT format, migration
  is bounded)
- Clerk must be reachable for new logins and token refresh (existing valid JWTs work offline
  against cached JWKS)
- Cannot self-host Clerk (Clerk is SaaS-only; self-hosted alternative would be better-auth or
  native implementation per the migration path above)

---

## Alternatives rejected

### Self-implemented Rust auth
The original design. Rejected because of permanent maintenance ownership, ongoing security
responsibility, and the opportunity cost of building auth instead of product features.
See the context section above.

### Self-hosted Supabase (GoTrue)
GoTrue is the auth component inside Supabase. Self-hosting Supabase requires running 10 Docker
containers to get 1 auth service. Operational overhead without meaningful benefit over Clerk.

### Keycloak
Java application, XML/UI-heavy configuration, significant operational complexity. Designed for
enterprise IdP federation, not SaaS product auth. Overkill for MVP; revisit only if on-premise
enterprise deployment is required.

### WorkOS
Purpose-built for enterprise SSO/SCIM. Better choice than Clerk when enterprise deals are
immediate. SSO connections cost $125/mo each. Recommended upgrade path if enterprise deals
arrive before Clerk Enterprise plan is cost-effective.

### Better Auth (open source, self-hosted)
TypeScript auth library. Good option if vendor dependency is unacceptable. Requires one extra
container on Vultr. Not selected for MVP because Clerk's free tier and zero operational burden
is superior for the launch phase.

---

## References

- [Clerk documentation](https://clerk.com/docs)
- [Clerk SvelteKit SDK](https://clerk.com/docs/references/svelte/overview)
- [Clerk JWT verification](https://clerk.com/docs/backend-requests/handling/manual-jwt)
- [Clerk webhooks (Svix)](https://clerk.com/docs/integrations/webhooks/overview)
- ADR-007 — SSO/SCIM (Phase 6 upgrade path)
- `ENTERPRISE-READINESS.md` §4 — SSO/SCIM roadmap
