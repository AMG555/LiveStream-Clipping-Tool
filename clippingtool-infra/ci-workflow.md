# GitHub Actions CI — ClippingTool

Save as `.github/workflows/ci.yml`

```yaml
# ─────────────────────────────────────────────────────────────────────────────
# ClippingTool CI
#
# Runs on every push and pull request to main/develop.
# Jobs:
#   api-build   — cargo build + cargo test (clippingtool-api)
#   worker-build — cargo build + cargo test (clippingtool-worker)
#   media-agent-build — cargo build (clippingtool-media-node/agent)
#   web-check   — svelte-check + tsc + npm audit
#   security    — cargo audit + npm audit
# ─────────────────────────────────────────────────────────────────────────────

name: CI

on:
  push:
    branches: [main, develop]
  pull_request:
    branches: [main, develop]

env:
  CARGO_TERM_COLOR: always
  RUST_VERSION: "1.79"

jobs:

  # ── Rust API ─────────────────────────────────────────────────────────────────
  api-build:
    name: API (Rust)
    runs-on: ubuntu-latest
    defaults:
      run:
        working-directory: clippingtool-api

    steps:
      - uses: actions/checkout@v4

      - name: Install Rust toolchain
        uses: dtolnay/rust-toolchain@stable
        with:
          toolchain: ${{ env.RUST_VERSION }}
          components: clippy, rustfmt

      - name: Cache Rust dependencies
        uses: Swatinem/rust-cache@v2
        with:
          workspaces: |
            clippingtool-api
            clippingtool-types

      - name: Check formatting
        run: cargo fmt --check

      - name: Clippy (deny warnings)
        run: cargo clippy -- -D warnings
        env:
          # Offline mode — no live DB needed for clippy
          SQLX_OFFLINE: "true"

      - name: Build (release)
        run: cargo build --release --locked
        env:
          SQLX_OFFLINE: "true"

      - name: Tests
        run: cargo test --locked
        env:
          SQLX_OFFLINE: "true"

  # ── Worker ───────────────────────────────────────────────────────────────────
  worker-build:
    name: Worker (Rust)
    runs-on: ubuntu-latest
    defaults:
      run:
        working-directory: clippingtool-worker

    steps:
      - uses: actions/checkout@v4

      - name: Install Rust toolchain
        uses: dtolnay/rust-toolchain@stable
        with:
          toolchain: ${{ env.RUST_VERSION }}
          components: clippy, rustfmt

      - name: Cache Rust dependencies
        uses: Swatinem/rust-cache@v2
        with:
          workspaces: |
            clippingtool-worker
            clippingtool-types

      - name: Check formatting
        run: cargo fmt --check

      - name: Clippy
        run: cargo clippy -- -D warnings

      - name: Build (release)
        run: cargo build --release --locked

      - name: Tests
        run: cargo test --locked

  # ── Media Node Agent ─────────────────────────────────────────────────────────
  media-agent-build:
    name: Media Node Agent (Rust)
    runs-on: ubuntu-latest
    defaults:
      run:
        working-directory: clippingtool-media-node/agent

    steps:
      - uses: actions/checkout@v4

      - name: Install Rust toolchain
        uses: dtolnay/rust-toolchain@stable
        with:
          toolchain: ${{ env.RUST_VERSION }}

      - name: Cache Rust dependencies
        uses: Swatinem/rust-cache@v2
        with:
          workspaces: clippingtool-media-node/agent

      - name: Build (release)
        run: cargo build --release --locked

      - name: Tests
        run: cargo test --locked

  # ── SvelteKit Frontend ───────────────────────────────────────────────────────
  web-check:
    name: Frontend (SvelteKit)
    runs-on: ubuntu-latest
    defaults:
      run:
        working-directory: clippingtool-web

    steps:
      - uses: actions/checkout@v4

      - name: Setup Node.js
        uses: actions/setup-node@v4
        with:
          node-version: "20"
          cache: "npm"
          cache-dependency-path: clippingtool-web/package-lock.json

      - name: Install dependencies
        run: npm ci

      - name: SvelteKit sync (generate $app types)
        run: npx svelte-kit sync

      - name: Type check
        run: npx svelte-check --tsconfig ./tsconfig.json
        env:
          # Stub public env vars for type checking
          PUBLIC_SUPABASE_URL: "https://stub.supabase.co"
          PUBLIC_SUPABASE_ANON_KEY: "stub-anon-key"
          PUBLIC_API_BASE_URL: "http://localhost:8080"

      - name: Build (SSR + client)
        run: npm run build
        env:
          PUBLIC_SUPABASE_URL: "https://stub.supabase.co"
          PUBLIC_SUPABASE_ANON_KEY: "stub-anon-key"
          PUBLIC_API_BASE_URL: "http://localhost:8080"

  # ── Security audits ──────────────────────────────────────────────────────────
  security:
    name: Security audit
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4

      - name: Install Rust toolchain
        uses: dtolnay/rust-toolchain@stable

      - name: Install cargo-audit
        run: cargo install cargo-audit --locked

      - name: Audit API dependencies
        run: cargo audit
        working-directory: clippingtool-api

      - name: Audit worker dependencies
        run: cargo audit
        working-directory: clippingtool-worker

      - name: Setup Node.js
        uses: actions/setup-node@v4
        with:
          node-version: "20"

      - name: npm audit (web)
        run: npm audit --audit-level=high
        working-directory: clippingtool-web

  # ── Docker build verification ─────────────────────────────────────────────────
  docker-verify:
    name: Docker build (verify)
    runs-on: ubuntu-latest
    # Only on pushes to main — PRs don't need the full Docker build
    if: github.event_name == 'push' && github.ref == 'refs/heads/main'

    steps:
      - uses: actions/checkout@v4

      - name: Build API image
        uses: docker/build-push-action@v5
        with:
          context: clippingtool-api
          file: clippingtool-api/Dockerfile
          push: false
          tags: clippingtool-api:ci

      - name: Build worker image
        uses: docker/build-push-action@v5
        with:
          context: clippingtool-worker
          file: clippingtool-worker/Dockerfile
          push: false
          tags: clippingtool-worker:ci
```

## Notes

- `SQLX_OFFLINE=true` uses `.sqlx/` query cache — requires `cargo sqlx prepare`
  to have been run with a live DB (P0 pre-deploy step, see `clippingtool-docs/architecture/MVP_GUIDE.md`)
- The `docker-verify` job only runs on pushes to `main` to avoid slowing down PRs
- For container registry push (GHCR), add login step and `push: true` with secrets:
  `GITHUB_TOKEN` (auto-provided) and set `images: ghcr.io/${{ github.repository }}/api`
