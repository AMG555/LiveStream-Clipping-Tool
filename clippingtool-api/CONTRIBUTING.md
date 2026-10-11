# Contributing to clippingtool-api

---

## Module conventions

Every domain module follows the three-layer pattern:

```
src/{domain}/
├── mod.rs         — re-exports, module documentation
├── handlers.rs    — Axum route handlers (HTTP boundary only)
├── service.rs     — business logic (no HTTP types, no sqlx types in signatures)
└── repository.rs  — SQLx queries (no business logic, returns domain types)
```

**Handlers** must not contain business logic. They:
1. Extract and validate input from the request
2. Call the service layer
3. Convert the result to an HTTP response

**Services** must not contain SQL. They:
1. Accept domain types (not HTTP types)
2. Orchestrate repository calls and side effects (Redis enqueue, MediaMTX API calls)
3. Return domain types or `AppError`

**Repositories** must not contain business logic. They:
1. Execute SQLx queries
2. Map database rows to domain types
3. Return `Result<T, sqlx::Error>`

---

## Authorization requirements

**Every handler that accesses tenant data must:**

1. Verify the JWT (handled by the auth middleware extractor)
2. Verify the user is a member of the requested organization with the required role
3. Pass `organization_id` to all repository queries (never query without it)

The PostgreSQL RLS policies provide a safety net, but application-level checks must
still be present. Defense in depth.

```rust
// Good: explicit organization check
async fn get_stream(
    State(state): State<AppState>,
    Extension(auth): Extension<AuthContext>,
    Path((org_id, stream_id)): Path<(OrganizationId, StreamId)>,
) -> ApiResult<Json<Stream>> {
    // 1. Verify org membership
    auth.require_org_member(org_id, Role::Editor)?;

    // 2. Query scoped to org
    let stream = state.streams_repo.get(org_id, stream_id).await?
        .ok_or_else(|| AppError::NotFound("stream".into()))?;

    Ok(Json(stream))
}
```

---

## Error handling

- Use `AppError` for all handler errors
- Never use `unwrap()` or `expect()` in handlers or services
- Use `?` to propagate errors
- Internal errors (database, Redis) are logged with full context and return a generic 500 to clients
- Never include internal error messages in HTTP responses

---

## Logging

Use `tracing` macros only. Never `println!` or `eprintln!`.

```rust
// Good
tracing::info!(org_id = %org_id, stream_id = %stream_id, "stream created");
tracing::error!(error = %e, "failed to connect to MediaMTX");

// Bad
println!("stream created");
```

**Never log:**
- Passwords or password hashes
- JWT tokens
- R2 secret keys
- Stream keys
- OAuth tokens

---

## Testing

Every handler must have at least:
- A success test (200/201/204)
- An unauthorized test (401 when no JWT)
- A forbidden test (403 when wrong org)
- A not found test (404 for missing resource)

Use `axum-test` for integration tests that test the full handler stack.

---

## PR checklist

Before opening a PR:

- [ ] `cargo test` passes
- [ ] `cargo clippy -- -D warnings` produces no warnings
- [ ] `cargo fmt` applied
- [ ] No `unwrap()` or `expect()` in production code paths
- [ ] Authorization checks present on all handlers accessing tenant data
- [ ] New database tables updated in `clippingtool-docs/architecture/ERD.md`
- [ ] New API routes added to `clippingtool-docs/api/openapi.yaml`
- [ ] `cargo audit` — no new critical/high advisories
