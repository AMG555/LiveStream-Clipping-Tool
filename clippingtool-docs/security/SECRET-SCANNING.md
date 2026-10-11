# Secret Scanning & Git History Purge Guide

**Document owner:** Engineering Lead / Security  
**Classification:** INTERNAL — do not share publicly  
**Last updated:** 2025-01-01

---

## Part 1 — Did any secrets ever reach Git history?

### Current status

This repository has **no Git history** (no `.git` directory as of initial scaffold).
The workspace was built file-by-file without a Git remote.

**Action before first commit / push:**

```bash
# 1. Check all .env.example files — confirm they contain NO real values
#    All entries should be empty (KEY=) or contain only placeholder text.
grep -rn "sk_live\|sk_test\|pk_live\|whsec_\|AKIA\|AIza\|r2_secret\|r2_access" \
     --include="*.env*" --include="*.json" --include="*.toml" --include="*.ts" \
     --include="*.svelte" --include="*.rs" .

# Expected output: zero matches
```

---

## Part 2 — How to scan an existing repo with history

If this project has been committed to Git elsewhere, run these tools:

### Tool 1: truffleHog (recommended)

```bash
pip install trufflehog
trufflehog git file://. --only-verified
# or for a remote:
trufflehog git https://github.com/your-org/clippingtool-api
```

### Tool 2: gitleaks

```bash
# Install: https://github.com/gitleaks/gitleaks
gitleaks detect --source . --verbose
# Scan all branches and tags:
gitleaks detect --source . --log-opts="--all"
```

### Tool 3: git-secrets (AWS)

```bash
git secrets --scan-history
```

---

## Part 3 — What to look for in history

Run these patterns against all commits on all branches:

```bash
# Scan every commit, all branches
git log --all --full-history -p | grep -E \
  'sk_(live|test)_[A-Za-z0-9]+|pk_(live|test)_[A-Za-z0-9]+|whsec_[A-Za-z0-9/+=]+|AKIA[0-9A-Z]{16}|AIzaSy[A-Za-z0-9_-]{33}|[Pp]assword\s*=\s*['\"][^'\"]{8,}|DATABASE_URL=.*:[^@]+@'
```

---

## Part 4 — Purging secrets from history

**WARNING:** This rewrites history. Everyone who has cloned the repo MUST:
1. Delete their local clone
2. Re-clone from the purged remote
3. Rebase any open branches (do NOT merge old branches)

### Method 1: git-filter-repo (preferred, faster than BFG)

```bash
# Install
pip install git-filter-repo

# Remove a specific file from all history
git filter-repo --path clippingtool-api/.env --invert-paths --force

# Replace a secret string with a placeholder in all history
git filter-repo --replace-text <(echo "sk_live_XXXX==>REDACTED") --force

# Force push to all remotes
git push origin --force --all
git push origin --force --tags
```

### Method 2: BFG Repo Cleaner

```bash
# Install: https://rtyler.github.io/bfg/
java -jar bfg.jar --replace-text secrets.txt your-repo.git
cd your-repo.git
git reflog expire --expire=now --all
git gc --prune=now --aggressive
git push origin --force --all
```

Where `secrets.txt` contains one secret per line:

```
sk_live_XXXXXXXX==>REDACTED
whsec_XXXXXXXX==>REDACTED
```

---

## Part 5 — What breaks when you rewrite history

| Who | Impact | Action required |
|-----|--------|-----------------|
| Anyone with a local clone | All commit SHAs change | Delete local repo, re-clone |
| Open Pull Requests | PR base commits become invalid | Close and re-open, or rebase |
| CI/CD pipelines that reference commit SHAs | May fail | Update pipeline references |
| Deployment systems using SHA pinning | Will fail | Update pinned SHAs |
| Anyone who has forked the repo | Fork history unchanged | They must re-fork |
| GitHub/GitLab commit links in issues | Links break | Update issue links |

---

## Part 6 — IMMEDIATE credential rotation (if a secret leaked)

If you find any real secret in history, **rotate FIRST, purge second**.

| Secret | Where to rotate |
|--------|----------------|
| `SUPABASE_SERVICE_ROLE_KEY` | Supabase Dashboard → Project Settings → API → Roll service_role key, redeploy API |
| `SUPABASE_AUTH_JWKS_URL` (if key compromised) | Supabase Dashboard → Auth → JWT Settings → Rotate signing keys |
| `R2_ACCESS_KEY_ID` + `R2_SECRET_ACCESS_KEY` | Cloudflare Dashboard → R2 → Manage API Tokens → Delete + recreate |
| `DATABASE_URL` password | Supabase Dashboard → Database → Reset database password, redeploy API |
| `REDIS_URL` auth token | Upstash Dashboard → Redis database → Reset token, redeploy API |
| `NODE_API_TOKEN` | Generate new token in the admin UI, update all media nodes |
| `MEDIAMTX_API_TOKEN` | Update `mediamtx.yml` on each node, restart MediaMTX |

**Never reuse a compromised credential after rotation.**

---

## Part 7 — Preventing future leaks

### .gitignore entries (required in every repo)

```gitignore
# Real env files — NEVER commit these
.env
.env.local
.env.development
.env.production
.env.staging

# Keep only the example
!.env.example
```

### Pre-commit hook (install once per developer machine)

```bash
# Install detect-secrets
pip install detect-secrets

# Scan before every commit
cat > .git/hooks/pre-commit << 'EOF'
#!/bin/sh
detect-secrets scan --baseline .secrets.baseline
if detect-secrets audit .secrets.baseline; then
  echo "✓ No secrets detected"
else
  echo "✗ Potential secrets detected. Review .secrets.baseline"
  exit 1
fi
EOF
chmod +x .git/hooks/pre-commit
```

### GitHub / GitLab secret scanning

- GitHub: Settings → Code security → Secret scanning → Enable
- GitLab: Settings → Security & Compliance → Secret Detection → Enable
- Cloudflare: Uses Cloudflare Secret Scanning automatically for its own API tokens

---

## Part 8 — Security rules for this project (enforced)

1. ✅ **No keys in frontend** — only `PUBLIC_SUPABASE_URL` and `PUBLIC_SUPABASE_ANON_KEY` are in the browser. All other keys are server-side env vars only. `SUPABASE_SERVICE_ROLE_KEY` is NEVER in browser code.
2. ✅ **No `.env` files in git** — `.gitignore` must exclude all `.env` files except `.env.example`.
3. ✅ **`.env.example` contains no real values** — only empty placeholders.
4. ✅ **Supabase Auth handles auth** — no passwords stored in our DB.
5. ✅ **R2 credentials never in browser** — presigned URLs only, 15-minute TTL.
6. ✅ **Structured logging** — no tokens, passwords, emails, or secrets are ever logged.
7. ✅ **OAuth tokens encrypted at rest** — destination credentials encrypted per ADR-008, never plaintext in DB.
