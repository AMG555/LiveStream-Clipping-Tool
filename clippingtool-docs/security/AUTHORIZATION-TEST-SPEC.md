# Authorization Test Specification

**Classification:** INTERNAL  
**Owner:** Engineering Lead  
**Purpose:** Authoritative list of security tests that MUST pass before every production deployment.  
**Baseline:** OWASP API Security Top 10 (BOLA/IDOR is #1)

> These tests are more valuable than any security product.
> Implement them as automated tests. Run them on every CI build.
> A deployment that breaks any of these tests must not reach production.

---

## Test categories

1. [Tenant isolation (BOLA/IDOR)](#1-tenant-isolation)
2. [Role-based access control (RBAC)](#2-rbac)
3. [Authentication](#3-authentication)
4. [Resource limits and abuse prevention](#4-resource-limits)
5. [SSRF protection](#5-ssrf-protection)
6. [MediaMTX authentication](#6-mediamtx-authentication)
7. [R2 access control](#7-r2-access-control)

---

## 1. Tenant isolation

These tests verify that a user from Tenant A cannot access Tenant B's resources under any circumstances.

### Streams

```
✓ AUTH: Tenant A user CAN list own streams (GET /v1/streams → 200)
✓ IDOR: Tenant A user CANNOT get Tenant B's stream by ID (GET /v1/streams/{B_stream_id} → 403 or 404)
✓ IDOR: Tenant A user CANNOT update Tenant B's stream (PATCH /v1/streams/{B_stream_id} → 403 or 404)
✓ IDOR: Tenant A user CANNOT start Tenant B's stream (POST /v1/streams/{B_stream_id}/start → 403)
✓ IDOR: Tenant A user CANNOT stop Tenant B's stream (POST /v1/streams/{B_stream_id}/stop → 403)
✓ IDOR: Tenant A user CANNOT rotate Tenant B's stream key (POST /v1/streams/{B_stream_id}/rotate-key → 403)
```

### Clips

```
✓ AUTH: Tenant A user CAN list own clips (GET /v1/clips → 200)
✓ IDOR: Tenant A user CANNOT get Tenant B's clip (GET /v1/clips/{B_clip_id} → 403 or 404)
✓ IDOR: Tenant A user CANNOT create a clip referencing Tenant B's stream (POST /v1/clips → 403)
✓ IDOR: Tenant A user CANNOT export Tenant B's clip (POST /v1/clips/{B_clip_id}/export → 403)
✓ IDOR: Tenant A user CANNOT delete Tenant B's clip (DELETE /v1/clips/{B_clip_id} → 403)
```

### Recordings

```
✓ IDOR: Tenant A user CANNOT list Tenant B's recording segments (GET /v1/recordings/segments?stream_id={B} → 403)
✓ IDOR: Tenant A user CANNOT access a specific Tenant B recording segment
```

### Assets

```
✓ AUTH: Tenant A user CAN get upload URL for own org
✓ IDOR: Tenant A user CANNOT get upload URL scoped to Tenant B's org
✓ IDOR: Tenant A user CANNOT list Tenant B's assets
```

### Destinations

```
✓ AUTH: Tenant A user CAN list own destinations
✓ IDOR: Tenant A user CANNOT get Tenant B's destination (includes RTMP keys/OAuth tokens)
✓ IDOR: Tenant A user CANNOT update Tenant B's destination
✓ IDOR: Tenant A user CANNOT delete Tenant B's destination
```

### Organizations and users

```
✓ IDOR: Tenant A user CANNOT view Tenant B's organization details
✓ IDOR: Tenant A user CANNOT list Tenant B's organization members
✓ IDOR: Tenant A user CANNOT invite users to Tenant B's organization
```

### Jobs

```
✓ IDOR: Tenant A user CANNOT view status of Tenant B's processing job
✓ IDOR: Tenant A user CANNOT cancel Tenant B's job
```

---

## 2. RBAC

These tests verify that the role system is enforced correctly within a single organization.

### Editor role limitations

```
✓ Editor CAN create a clip (POST /v1/clips → 200)
✓ Editor CAN view streams (GET /v1/streams → 200)
✓ Editor CANNOT delete the organization (DELETE /v1/organizations/{id} → 403)
✓ Editor CANNOT invite members (POST /v1/organizations/{id}/members → 403)
✓ Editor CANNOT create destinations (POST /v1/destinations → 403)
```

### Publisher role limitations

```
✓ Publisher CAN publish a clip (POST /v1/publishing → 200)
✓ Publisher CAN view clips (GET /v1/clips → 200)
✓ Publisher CANNOT create a stream (POST /v1/streams → 403)
✓ Publisher CANNOT delete a clip (DELETE /v1/clips/{id} → 403)
```

### Admin role capabilities

```
✓ Admin CAN manage members (POST /v1/organizations/{id}/members → 200)
✓ Admin CAN create destinations (POST /v1/destinations → 200)
✓ Admin CAN start/stop streams (POST /v1/streams/{id}/start → 200)
✓ Admin CANNOT delete the organization (DELETE /v1/organizations/{id} → 403, owner-only)
```

### Owner role capabilities

```
✓ Owner CAN delete the organization
✓ Owner CAN manage billing (when implemented)
✓ Owner CAN transfer ownership
```

---

## 3. Authentication

### JWT validation

```
✓ Valid Supabase Auth JWT → request proceeds (200)
✓ Expired JWT (exp in past) → 401 Unauthorized
✓ JWT with invalid signature (tampered payload) → 401 Unauthorized
✓ JWT with alg:none → 401 Unauthorized (algorithm not allowed)
✓ JWT signed with wrong key → 401 Unauthorized
✓ JWT with wrong audience (aud != "authenticated") → 401 Unauthorized
✓ service_role JWT → 401 Unauthorized (explicitly rejected)
✓ No Authorization header → 401 Unauthorized
✓ Authorization header without Bearer prefix → 401 Unauthorized
✓ Empty Bearer token → 401 Unauthorized
✓ Malformed JWT (not three base64 parts) → 401 Unauthorized
```

### User state

```
✓ Disabled user in Supabase Auth → 401 Unauthorized (on next request after disable)
✓ User not in public.users table → 401 Unauthorized (JIT lookup fails, no orphaned auth)
```

### Dev bypass

```
✓ AUTH_DEV_BYPASS=true in release build → API startup fails (hard block)
✓ AUTH_DEV_BYPASS=true in debug build → dev user injected correctly
```

---

## 4. Resource limits

### API rate limits

```
✓ >100 requests/15min from same IP to general API → 429 Too Many Requests
✓ >10 requests/15min from same IP to auth endpoints → 429 Too Many Requests
✓ Rate limit headers present on 429 response (Retry-After)
```

### Request size limits

```
✓ Request body > configured limit → 413 Request Entity Too Large
✓ Excessively long string field → 400 Bad Request (validation rejection)
✓ URL-length attack (extremely long path) → 414 or 400
```

### Clip creation limits

```
✓ Clip duration exceeds MAX_CLIP_DURATION → 400 Bad Request
✓ Concurrent job count > MAX_CONCURRENT_JOBS → 429 or queued response
```

---

## 5. SSRF protection

Tests for the SSRF guard in `infrastructure/security.rs`.

```
✓ URL pointing to 127.0.0.1 → 400 Bad Request ("private IP address")
✓ URL pointing to localhost → 400 Bad Request
✓ URL pointing to 10.0.0.1 (RFC1918) → 400 Bad Request
✓ URL pointing to 172.16.0.1 (RFC1918) → 400 Bad Request
✓ URL pointing to 192.168.1.1 (RFC1918) → 400 Bad Request
✓ URL pointing to 169.254.169.254 (cloud metadata) → 400 Bad Request
✓ URL pointing to 100.64.0.1 (shared address space) → 400 Bad Request
✓ URL with http:// scheme (not https) → 400 Bad Request (for import endpoints)
✓ URL with file:// scheme → 400 Bad Request
✓ URL with javascript: scheme → 400 Bad Request
✓ Valid https:// URL to external host → allowed through (for import endpoints)
```

---

## 6. MediaMTX authentication

```
✓ RTMP publish with valid stream key → accepted
✓ RTMP publish with invalid stream key → rejected (401/403 from MediaMTX hook)
✓ RTMP publish with revoked stream key → rejected
✓ RTMP publish with another tenant's stream key → rejected (wrong path)
✓ MediaMTX API (port 9997) not reachable from Internet (firewall test)
✓ MediaMTX metrics not reachable from Internet
✓ MediaMTX pprof not reachable from Internet
```

---

## 7. R2 access control

```
✓ R2 bucket is NOT publicly accessible (direct bucket URL → 403)
✓ Presigned URL for Tenant A's object works for Tenant A
✓ Presigned URL for Tenant A's object DOES NOT work if constructed with Tenant B path
✓ Expired presigned URL → 403 (R2 enforces expiry)
✓ Presigned URL requires correct HTTP method (GET URL cannot be used for PUT)
✓ R2 object keys use UUID-based paths (non-guessable)
✓ Tenant A user CANNOT generate a presigned URL for Tenant B's R2 prefix
```

---

## Test implementation notes

### Recommended test setup

```rust
// In clippingtool-api/tests/authorization_tests.rs

// Create two test tenants
let (tenant_a, user_a) = create_test_tenant("tenant-a").await;
let (tenant_b, user_b) = create_test_tenant("tenant-b").await;

// Create a stream in Tenant B
let stream_b = create_test_stream(&tenant_b).await;

// Attempt access from Tenant A
let response = authenticated_client(&user_a)
    .get(format!("/v1/streams/{}", stream_b.id))
    .send()
    .await;

// Must be 403 or 404 — never 200 with Tenant B's data
assert!(
    response.status() == 403 || response.status() == 404,
    "IDOR vulnerability: Tenant A accessed Tenant B's stream"
);
```

### Test environment setup

- Use separate test database with known fixture data
- Use `axum-test` crate for handler-level tests
- Run authorization tests in CI on every pull request
- Authorization test failures are **blocking** — no merge until fixed

### What a failure means

A failing authorization test is a **potential data breach**.
Do not dismiss failures as "flaky tests." Investigate immediately.
If a test is consistently failing in a new environment, the most likely cause
is a missing or broken RLS policy or a handler missing an authorization check.

---

## Regression test after every architecture change

Whenever any of the following change, re-run the full authorization test suite:

```
- Any database migration that modifies RLS policies
- Any handler that is added or modified
- Any auth middleware change
- Any RBAC change
- Any organization membership logic change
- Any change to the JWT validation path
- Any change to the RLS session variable setting
```

Do not rely on manual testing for security-critical paths.
