# ADR-007: SSO and SCIM Identity Federation

**Status:** Accepted  
**Date:** 2024-01-01  
**Deciders:** Platform Engineering, Product  
**Tags:** auth, enterprise, security

---

## Context

ClippingTool targets enterprise broadcast teams. Enterprise procurement and IT security departments require:

1. **Single Sign-On (SSO):** employees authenticate with their corporate IdP (Okta, Azure AD, Google Workspace) — not a separate ClippingTool password
2. **SCIM 2.0 provisioning:** IT can automate user onboarding and offboarding without manual intervention in the ClippingTool admin UI
3. **MFA delegation:** the IdP enforces MFA policy; ClippingTool trusts the IdP assertion

Without SSO/SCIM, enterprise deals stall at IT security review.

The MVP ships with JWT-based auth and organization/role membership — a clean foundation that is **compatible** with SSO/SCIM without architectural rework.

---

## Decision

### Protocol support

Support both **OIDC** and **SAML 2.0**:

| Protocol | Priority | Reason |
|----------|----------|--------|
| OIDC | Phase 6, first | Simpler to implement; covers Google Workspace, Okta modern, Azure AD modern |
| SAML 2.0 | Phase 6, second | Required for legacy enterprise Okta configs, Ping Identity, some Azure AD deployments |

Both protocols map IdP user identity to a ClippingTool `users` record and organization membership.

### SSO configuration per organization

SSO is configured at the **organization level**, not globally. Each organization can have one SSO configuration.

```sql
organization_sso_configs (
    id                  UUID PRIMARY KEY,
    organization_id     UUID NOT NULL REFERENCES organizations(id),
    protocol            TEXT NOT NULL CHECK (protocol IN ('oidc', 'saml2')),
    -- OIDC
    issuer_url          TEXT,
    client_id           TEXT,
    client_secret_ref   TEXT,   -- KMS key reference (see ADR-008)
    -- SAML 2.0
    idp_metadata_url    TEXT,
    idp_entity_id       TEXT,
    sp_certificate_ref  TEXT,   -- KMS key reference
    -- Policy
    enabled             BOOLEAN NOT NULL DEFAULT false,
    enforce_sso         BOOLEAN NOT NULL DEFAULT false,
    attribute_mapping   JSONB   NOT NULL DEFAULT '{}',
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW()
)
```

`enforce_sso = true` blocks all password-based logins for the organization. This satisfies IT security requirements that eliminate parallel login paths.

### OIDC login flow

```
1. User enters email at /login
2. API resolves email domain → organization → SSO config
3. If SSO enabled:
     a. Generate state + nonce (stored in Redis, 10-minute TTL)
     b. Redirect to IdP authorization URL with state, nonce, scopes
4. IdP authenticates user
5. IdP redirects to /auth/callback?code=...&state=...
6. API validates state (CSRF protection)
7. API exchanges code for ID token via IdP token endpoint
8. API validates ID token:
     - signature against IdP JWKS
     - iss matches configured issuer
     - aud matches client_id
     - exp not expired
     - nonce matches stored nonce
9. Extract user identity from ID token claims
10. Apply attribute_mapping to extract email, name, role hint
11. Upsert user record (create on first login)
12. Issue ClippingTool session JWT
13. Delete nonce from Redis
14. Redirect to dashboard
```

### SAML 2.0 login flow

```
1. User enters email at /login
2. API resolves email domain → organization → SSO config
3. If SAML configured:
     a. Generate SAML AuthnRequest (signed with SP private key)
     b. Redirect to IdP SSO URL with encoded AuthnRequest
4. IdP authenticates user
5. IdP POST-binds SAML Response to /auth/saml/callback
6. API validates SAML Response:
     - signature against IdP certificate from metadata
     - Issuer matches idp_entity_id
     - InResponseTo matches AuthnRequest ID
     - NotBefore / NotOnOrAfter
     - Destination matches our ACS URL
7. Extract NameID and attributes from assertion
8. Upsert user record
9. Issue ClippingTool session JWT
10. Redirect to dashboard
```

### SCIM 2.0 provisioning

SCIM endpoints are scoped per organization and use a dedicated long-lived bearer token (not a user JWT):

```
Base URL: /scim/v2/
Authentication: Bearer <scim_token>
```

SCIM token stored with KMS encryption (see ADR-008).

Endpoints implemented:

```
POST   /scim/v2/Users              create user
GET    /scim/v2/Users/{id}         get user
PUT    /scim/v2/Users/{id}         replace user
PATCH  /scim/v2/Users/{id}         update user / deactivate (active=false)
DELETE /scim/v2/Users/{id}         deprovision user
GET    /scim/v2/Users?filter=...   list/filter users

POST   /scim/v2/Groups             create group
PATCH  /scim/v2/Groups/{id}        update group membership
DELETE /scim/v2/Groups/{id}        remove group
GET    /scim/v2/Groups             list groups
```

SCIM `active=false` maps to `users.status = 'deactivated'`. All existing sessions for that user are invalidated immediately (delete from Redis session store or bump `sessions_invalidated_at` timestamp checked at JWT validation).

SCIM groups map to ClippingTool roles via `attribute_mapping`:

```json
{
  "group_mappings": {
    "ClippingTool-Editors":    "editor",
    "ClippingTool-Publishers": "publisher",
    "ClippingTool-Admins":     "administrator"
  }
}
```

### Just-in-time provisioning vs SCIM

Support both:

| Mode | Behavior |
|------|----------|
| JIT only | User account created on first SSO login |
| SCIM + JIT | User account pre-provisioned by SCIM; JIT updates on login |
| SCIM strict | User must be SCIM-provisioned before login is permitted |

Default: JIT only (simplest). Enterprise customers who need SCIM enable it explicitly.

---

## Consequences

### Positive

- Unblocks enterprise procurement: SSO/SCIM are table-stakes requirements
- Reduces IT security friction (no separate passwords, no manual off-boarding)
- Delegates MFA enforcement to the customer's IdP (no need to build our own MFA for SSO users)
- SCIM deprovisioning prevents orphaned accounts when employees leave

### Negative

- SSO/SAML implementation is moderately complex; a battle-tested Rust SAML library may not exist — evaluate `samael` crate or write a thin wrapper against `xmlsec`
- Each IdP has quirks; expect integration testing effort for each major IdP (Okta, Azure AD, Google)
- SCIM group mapping must be kept in sync when ClippingTool role names change

### Constraints

- SSO client secrets and SCIM bearer tokens MUST be stored with KMS envelope encryption (see ADR-008) — never as plaintext in PostgreSQL
- All SSO and SCIM events MUST be written to `audit_logs` with the actor identified as `system/scim` or `system/sso`
- `enforce_sso` mode must be owner-only to prevent accidental lockout

---

## Alternatives considered

### Use a third-party auth provider (Auth0, WorkOS, Clerk)

**WorkOS** in particular is purpose-built for enterprise SSO/SCIM SaaS integration and handles IdP integration complexity. Rejected for the following reasons:

- Adds a per-MAU cost that compounds at scale
- Introduces a third-party dependency in the authentication critical path
- The ClippingTool auth model is simple enough that in-house implementation is tractable
- WorkOS remains a valid fallback if Phase 6 implementation proves more complex than expected

### OIDC only, no SAML 2.0

Simpler. Rejected because SAML 2.0 is still required by a significant fraction of enterprise customers using legacy Okta configurations and Ping Identity.

---

## References

- [RFC 7643 — SCIM Core Schema](https://www.rfc-editor.org/rfc/rfc7643)
- [RFC 7644 — SCIM Protocol](https://www.rfc-editor.org/rfc/rfc7644)
- [OpenID Connect Core 1.0](https://openid.net/specs/openid-connect-core-1_0.html)
- [SAML 2.0 Technical Overview](https://docs.oasis-open.org/security/saml/Post2.0/sstc-saml-tech-overview-2.0.html)
- ADR-008 — KMS/Secrets envelope encryption (dependency for credential storage)
- `ENTERPRISE-READINESS.md` Section 4 — implementation guidance
