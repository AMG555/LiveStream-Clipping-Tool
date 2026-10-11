# clippingtool-types

Shared Rust types for the ClippingTool platform. This is the **contract layer** between
`clippingtool-api` (which enqueues jobs) and `clippingtool-worker` (which consumes them).

Both repos depend on this crate. Do not duplicate type definitions across services.

---

## What's in this crate

| Module | Contents |
|---|---|
| `src/ids.rs` | Domain ID newtypes (`OrganizationId`, `StreamId`, `ClipId`, etc.) |
| `src/queues.rs` | Redis queue name constants |
| `src/errors.rs` | Shared `ErrorCode` enum for API responses |
| `src/api/mod.rs` | `ApiResponse<T>`, `ApiError`, `PaginatedResponse<T>` |
| `src/jobs/` | Job message structs for all 5 queue types |

---

## How to depend on this crate

### In local development (path dependency)

Both `clippingtool-api` and `clippingtool-worker` should be cloned as siblings:

```
~/projects/
  clippingtool-types/
  clippingtool-api/
  clippingtool-worker/
```

In `Cargo.toml`:

```toml
[dependencies]
clippingtool-types = { path = "../clippingtool-types" }
```

### In CI / production (git dependency)

```toml
[dependencies]
clippingtool-types = { git = "https://github.com/yourorg/clippingtool-types", tag = "v0.1.0" }
```

Always pin to a tag — never depend on `main` branch in production.

---

## Adding a new job type

1. Create `src/jobs/{name}.rs` with the job struct
2. Add re-export in `src/jobs/mod.rs`
3. Add a `JobPayload` variant in `src/jobs/mod.rs`
4. Add the queue name constant in `src/queues.rs`
5. Add to `ALL_QUEUES` in `src/queues.rs`
6. Bump version in `Cargo.toml` (minor version for additive changes)
7. Add entry to `CHANGELOG.md`
8. Update `clippingtool-api` to enqueue to the new queue
9. Update `clippingtool-worker` to consume from the new queue

---

## Versioning policy

This crate follows semantic versioning:

- **Patch** (`0.1.x`): Bug fixes only, no struct changes
- **Minor** (`0.x.0`): New fields (all `Option<T>` with `#[serde(default)]`), new job types, new error codes
- **Major** (`x.0.0`): Removing fields, renaming fields, breaking changes to existing queue schemas

### Breaking change procedure

1. Drain affected Redis queues before deploying the new version
2. Deploy `clippingtool-worker` with the new version first
3. Deploy `clippingtool-api` with the new version second
4. Old queued messages with the old schema will be deserialized by the old worker

---

## Build and test

```bash
cargo build
cargo test
cargo clippy -- -D warnings
```
