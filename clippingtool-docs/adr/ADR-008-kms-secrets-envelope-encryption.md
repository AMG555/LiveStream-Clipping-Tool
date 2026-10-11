# ADR-008: KMS Secrets Management and Envelope Encryption

**Status:** Accepted  
**Date:** 2024-01-01  
**Deciders:** Platform Engineering, Security  
**Tags:** security, secrets, encryption, compliance

---

## Context

ClippingTool stores secrets that belong to customers: YouTube API keys, Facebook stream tokens, RTMP push credentials, and SSO client secrets. If the PostgreSQL database is compromised, these secrets must not be recoverable by the attacker.

Current MVP state: destination credentials are stored in a dedicated `destination_credentials` table with application-level and RLS-based access control. This protects against cross-tenant reads and unauthorized API access. It does **not** protect against:

- Database backup exfiltration (backups are often stored with weaker access controls than the live DB)
- Compromised database superuser credentials
- Snapshot copies taken without application-layer enforcement

Additionally, storing credentials as plaintext fails SOC 2 Trust Service Criteria CC6.1 (logical and physical access controls) and is a blocker for enterprise security reviews.

---

## Decision

### Envelope encryption for all stored secrets

Every secret value stored in PostgreSQL uses **envelope encryption**:

```
Secret value (plaintext)
        │
        ▼
AES-256-GCM encryption
        │   using: Data Encryption Key (DEK) — 32 random bytes, unique per secret
        ▼
Encrypted secret value  → stored in DB (encrypted_value BYTEA)

DEK
        │
        ▼
KMS Encrypt API call
        │   using: Master Key — lives only in KMS, never written to disk by us
        ▼
Encrypted DEK (key_ciphertext) → stored in DB (key_ciphertext BYTEA)
Key reference                  → stored in DB (encryption_key_id TEXT)
```

To read a secret:
1. Fetch `key_ciphertext` + `encryption_key_id` from DB
2. Call `KMS.Decrypt(key_ciphertext, key_id)` → plaintext DEK
3. AES-256-GCM decrypt `encrypted_value` with DEK → plaintext secret

The master key never leaves the KMS. An attacker with full DB read access gains only ciphertext.

### KMS provider selection

| Scenario | KMS provider |
|----------|-------------|
| Vultr + Cloudflare-first deployment (default) | **Cloudflare Workers Secrets** — zero extra infrastructure, integrates with Cloudflare edge |
| Complex rotation / multi-cloud future | **HashiCorp Vault** — most flexible, dynamic secrets, complex to operate |
| Microsoft-centric enterprise | **Azure Key Vault** |

**Default recommendation:** Cloudflare Workers Secrets for Phase 5. It requires no additional servers, integrates naturally with the existing Cloudflare stack, and has no per-call cost.

If the team needs more complex secret rotation or multi-region dynamic secrets, **HashiCorp Vault** is an acceptable alternative with equivalent security properties.

### Database schema changes

#### destination_credentials

```sql
-- Remove plaintext column (via migration after backfilling)
ALTER TABLE destination_credentials
    ADD COLUMN encrypted_value   BYTEA       NOT NULL,
    ADD COLUMN key_ciphertext    BYTEA       NOT NULL,
    ADD COLUMN encryption_key_id TEXT        NOT NULL,
    ADD COLUMN encrypted_at      TIMESTAMPTZ NOT NULL DEFAULT NOW();

-- After confirming all rows migrated:
ALTER TABLE destination_credentials DROP COLUMN credential_value;
```

#### organization_sso_configs

```sql
-- SSO client secrets and certificates use same envelope pattern
ALTER TABLE organization_sso_configs
    ADD COLUMN client_secret_ciphertext  BYTEA,
    ADD COLUMN client_secret_key_ref     TEXT,
    ADD COLUMN sp_cert_ciphertext        BYTEA,
    ADD COLUMN sp_cert_key_ref           TEXT;
```

#### scim_configs (new table)

```sql
CREATE TABLE organization_scim_configs (
    id                      UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    organization_id         UUID        NOT NULL REFERENCES organizations(id),
    token_ciphertext        BYTEA       NOT NULL,
    token_key_ref           TEXT        NOT NULL,
    enabled                 BOOLEAN     NOT NULL DEFAULT true,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    rotated_at              TIMESTAMPTZ
);
```

### Rust implementation

```
clippingtool-api/src/infrastructure/
├── kms/
│   ├── mod.rs          ← KmsClient trait (interface, not implementation)
│   ├── aws.rs          ← AwsKmsClient impl
│   ├── vault.rs        ← VaultKmsClient impl (Phase 6 / multi-cloud)
│   └── envelope.rs     ← seal() / unseal() using AES-256-GCM + DEK
```

`KmsClient` trait:

```rust
#[async_trait]
pub trait KmsClient: Send + Sync {
    /// Encrypt a DEK with the master key. Returns (key_ciphertext, key_id).
    async fn encrypt_dek(&self, dek: &[u8]) -> Result<(Vec<u8>, String)>;

    /// Decrypt a DEK using the stored key_ciphertext and key_id.
    async fn decrypt_dek(&self, key_ciphertext: &[u8], key_id: &str) -> Result<Vec<u8>>;
}
```

`envelope.rs`:

```rust
/// Seal a plaintext secret. Returns (encrypted_value, key_ciphertext, key_id).
pub async fn seal(
    kms: &dyn KmsClient,
    plaintext: &[u8],
) -> Result<(Vec<u8>, Vec<u8>, String)> {
    let dek = generate_random_bytes(32);    // AES-256 key
    let encrypted_value = aes_256_gcm_encrypt(&dek, plaintext)?;
    let (key_ciphertext, key_id) = kms.encrypt_dek(&dek).await?;
    Ok((encrypted_value, key_ciphertext, key_id))
}

/// Unseal a stored secret.
pub async fn unseal(
    kms: &dyn KmsClient,
    encrypted_value: &[u8],
    key_ciphertext: &[u8],
    key_id: &str,
) -> Result<Vec<u8>> {
    let dek = kms.decrypt_dek(key_ciphertext, key_id).await?;
    aes_256_gcm_decrypt(&dek, encrypted_value)
}
```

DEKs are **not cached** in application memory beyond the duration of a single request. This limits the blast radius of a memory-disclosure vulnerability.

### Key rotation

Cloudflare Workers Secrets and HashiCorp Vault both support key rotation. For ClippingTool, annual rotation is sufficient for Phase 5.

For explicit rotation (e.g. responding to a suspected key compromise):

```
1. Create new KMS key (or new key version)
2. Background job: SELECT id, key_ciphertext, encryption_key_id, encrypted_value
                   FROM destination_credentials
                   WHERE encryption_key_id = 'old_key_id'
3. For each row:
     a. unseal() with old key
     b. seal() with new key
     c. UPDATE row with new ciphertext
4. Deactivate old key in KMS
```

This is a background operation with no downtime and no user-facing impact.

### Secret access audit

Every call to `unseal()` MUST be logged to `audit_logs`:

```
{
  action: "credential.decrypted",
  actor_id: <user or system>,
  resource_type: "destination_credential",
  resource_id: <credential_id>,
  organization_id: <org_id>,
  metadata: {
    purpose: "rtmp_forward" | "oauth_refresh" | "scim_auth"
  }
}
```

This satisfies SOC 2 CC6.1 requirement for access monitoring of encryption keys.

### Environment secrets (API keys, DB passwords)

Secrets required at application startup (DATABASE_URL, REDIS_URL, KMS credentials) are managed separately:

| Environment | Method |
|-------------|--------|
| Development | `.env` file (git-ignored) |
| Staging | Systemd `EnvironmentFile=/etc/clippingtool/env` (root-owned, 600) |
| Production | Same as staging, or secrets injected at deploy time via CI/CD secrets |
| Future | Vault Agent sidecar or Cloudflare Workers Secrets auto-rotation |

**Never** store production secrets in environment variables set in `docker-compose.yml` committed to git.

---

## Consequences

### Positive

- Satisfies SOC 2 CC6.1 for encryption at rest of sensitive credentials
- Database backup exposure does not leak plaintext customer credentials
- Key rotation is operationally tractable (re-encrypt DEK only, not the data)
- Cloudflare Workers Secrets adds no servers to operate

### Negative

- Every secret read requires a KMS API call (network latency ~1-3ms per call)
- Cloudflare Workers Secrets has no per-call cost
- The `KmsClient` trait adds a dependency injection requirement to services that handle credentials

### Mitigations for KMS latency

- Destinations service reads credentials only when forwarding is activated, not on every API request
- SSO client secrets are read only during token exchange (low frequency)
- If KMS latency becomes a concern, cache the DEK (not the plaintext) in Redis with a short TTL (e.g. 5 minutes) — this is a Phase 6 optimization

---

## Migration plan

Plaintext credentials in the MVP must be migrated. The migration is a single-pass background job:

```
Phase 5 deploy:
  1. Add new columns (encrypted_value, key_ciphertext, encryption_key_id) as NULLABLE
  2. Run migration job: seal() each existing credential_value → populate new columns
  3. Add NOT NULL constraint once all rows are populated
  4. Remove credential_value column
  5. Update application code to use unseal() everywhere credential_value was read
```

Old code reads `credential_value`. New code reads via `unseal()`. Run both in parallel during the migration window, switch over atomically once all rows are encrypted.

---

## Alternatives considered

### Application-layer symmetric encryption with a fixed key

Store a single AES-256 key as an environment variable, encrypt all secrets with it. Simpler. Rejected because:

- Key rotation requires re-encrypting every secret simultaneously (atomicity problem)
- The key is accessible to all API instances and all operators who can read environment variables
- Provides weaker security guarantees than true envelope encryption with KMS access controls

### Column-level encryption in PostgreSQL (pgcrypto)

Use `pgp_sym_encrypt` with a key stored in the application. Rejected because:

- The key still lives outside the DB (same problem as above)
- Decryption happens in the DB engine — DB logs may leak plaintext in error messages
- Harder to audit which application code accessed which credentials

### No encryption (MVP default)

Keep plaintext until a customer requires it. Rejected because:

- Retroactive encryption requires a data migration that is riskier under active customer load
- The architecture change (adding `KmsClient` to the service layer) is cleaner done once than retrofitted
- SOC 2 CC6.1 is a Day 1 design requirement, not a Phase N afterthought

---

## References

- [Cloudflare Workers Secrets documentation](https://developers.cloudflare.com/workers/configuration/secrets/)
- [NIST SP 800-57 — Key management recommendations](https://csrc.nist.gov/publications/detail/sp/800-57-part-1/rev-5/final)
- ADR-007 — SSO/SCIM (depends on this ADR for credential storage)
- `ENTERPRISE-READINESS.md` Section 3 — implementation guidance
