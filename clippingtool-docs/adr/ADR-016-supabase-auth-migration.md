# ADR-016: Supabase Auth replaces Clerk as the authentication provider

**Status:** Accepted  
**Date:** 2025  
**Deciders:** Engineering lead  
**Supersedes:** ADR-010 (Clerk as auth provider)

---

## Context

ADR-010 selected Clerk as the authentication provider. During implementation the following constraints emerged:

1. **PostgreSQL RLS requires session-mode pooler.** The control plane uses `SET LOCAL app.current_org_id` to enforce row-level security per request. This is a transaction-scoped SET — it silently fails under Supavisor's **transaction-mode** pooler (port 6543). The only correct pooler for this codebase is **session-mode port 5432**.

2. **Supabase is already the database provider.** Because we are using Supabase PostgreSQL, Supabase Auth is provided at zero additional cost and ships with native Postgres integration. Using Clerk would mean paying for a third-party auth service on top of Supabase, while also managing a cross-service webhook to keep `public.users` in sync.

3. **Clerk webhook introduces operational coupling.** The Clerk `user.created` webhook required an HMAC-verified HTTP endpoint in the Rust API. Any downtime or misconfiguration of that endpoint causes user rows to go out of sync. A Postgres trigger eliminates the network hop entirely.

4. **JWT issuer alignment.** Supabase Auth issues RS256 JWTs from the project's own JWKS endpoint. The `JwksCache` infrastructure already in place is 100% reusable — only the claims struct changes.

---

## Decision

Replace Clerk with **Supabase Auth** as the sole authentication provider.

### Changes

| Layer | Before | After |
|---|---|---|
| Auth provider | Clerk (external SaaS) | Supabase Auth (included with Supabase project) |
| JWT algorithm | RS256 (Clerk JWKS) | RS256 (Supabase JWKS) |
| JWT `aud` claim | `clippingtool-api` | `authenticated` |
| JWT `sub` claim | Clerk user ID string | Supabase Auth UUID |
| User sync mechanism | Svix webhook → HTTP handler | Postgres trigger on `auth.users` |
| Frontend SDK | `@clerk/clerk-js` | `@supabase/supabase-js` + `@supabase/ssr` |
| `users.clerk_user_id` | required | deprecated (kept, nullable) |
| `users.auth_user_id` | absent | new UUID column, NOT NULL after backfill |
| Env vars | `CLERK_JWKS_URL`, `CLERK_AUDIENCE` | `SUPABASE_AUTH_JWKS_URL`, `SUPABASE_AUTH_AUDIENCE` |

### Database trigger (migration 011)

```sql
-- Fires on INSERT to auth.users (new Supabase signup)
CREATE OR REPLACE FUNCTION handle_supabase_auth_user_created()
RETURNS trigger AS $$
BEGIN
  INSERT INTO public.users (auth_user_id, email, display_name, status, created_at, updated_at)
  VALUES (
    NEW.id,
    NEW.email,
    COALESCE(NEW.raw_user_meta_data->>'display_name', split_part(NEW.email, '@', 1)),
    'active',
    now(),
    now()
  )
  ON CONFLICT (auth_user_id) DO NOTHING;
  RETURN NEW;
END;
$$ LANGUAGE plpgsql SECURITY DEFINER;
```

This trigger fires synchronously inside Supabase's Auth service. The user row exists in `public.users` **before the first API request** — no race condition is possible.

### JWT validation (Rust middleware)

The `JwksCache` in `auth/jwks.rs` is unchanged. Only `SupabaseClaims` replaces `ClerkClaims`:

```rust
#[derive(Debug, Deserialize)]
pub struct SupabaseClaims {
    pub sub: String,          // Supabase Auth UUID (auth.users.id)
    pub aud: String,          // "authenticated"
    pub exp: u64,
    pub iat: u64,
    pub email: Option<String>,
    pub role: Option<String>, // "authenticated" for users, "service_role" for service keys
    pub app_metadata: Option<serde_json::Value>,
    pub user_metadata: Option<serde_json::Value>,
}
```

**Service role JWTs are explicitly rejected** — any token with `role = "service_role"` returns 403 Forbidden at the middleware level, regardless of signature validity.

### Frontend

`@clerk/clerk-js` removed. Replaced with:

- `@supabase/supabase-js` — Supabase JS client (session management, auth API)
- `@supabase/ssr` — `createBrowserClient` for cookie-based sessions compatible with SvelteKit SSR

Custom login/register forms replace Clerk's pre-built components. This gives full control over UX styling and eliminates the Clerk dashboard dependency.

---

## Consequences

### Positive
- **Zero additional cost** — Supabase Auth is included in the Supabase project
- **No webhook** — user sync is a Postgres trigger (synchronous, transactional, no network hop)
- **Simpler dependency graph** — remove `@clerk/clerk-js`, remove `svix`, `hmac`, `base64` from webhook handler
- **Consistent JWT issuer** — same Supabase project issues both the auth tokens and owns the database
- **RLS works correctly** — session-mode pooler used throughout; `SET LOCAL app.current_org_id` works as intended

### Negative / tradeoffs
- **No Clerk dashboard** — organisation invitations, social OAuth config, and MFA must be configured in Supabase Auth dashboard or via SQL
- **Custom forms** — login/register UI must be maintained in-house (no pre-built Clerk components)
- **OAuth providers** — Google/GitHub OAuth must be configured in Supabase Auth (same effort as Clerk, different dashboard)

### Migration path for existing deployments
1. Run migration 011 to add `auth_user_id` column and triggers
2. Backfill `auth_user_id` from existing Clerk-linked rows via a one-time script
3. Deploy new API with `SUPABASE_AUTH_JWKS_URL` set
4. Deploy new frontend with `PUBLIC_SUPABASE_URL` + `PUBLIC_SUPABASE_ANON_KEY`
5. Remove `CLERK_*` env vars after all sessions have expired (typically 7 days)
6. Remove legacy Clerk fields from `users` table in a future migration

---

## References

- [Supabase Auth documentation](https://supabase.com/docs/guides/auth)
- [Supabase JS client](https://supabase.com/docs/reference/javascript)
- [ADR-010](./ADR-010-clerk-auth-provider.md) — superseded
- Migration 011: `clippingtool-infra/migrations/011_supabase_auth.sql`
