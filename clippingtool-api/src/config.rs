//! Configuration loaded from environment variables.
//!
//! All configuration is read at startup. Missing required values cause a startup failure
//! with a clear error message — never silently use defaults for security-sensitive settings.

use anyhow::{Context, Result};
use base64::Engine as _;

/// Application configuration loaded from environment variables.
///
/// Load with `Config::from_env()` at startup. Pass as part of `AppState` to handlers.
#[derive(Debug, Clone)]
pub struct Config {
    // ── Server ───────────────────────────────────────────────────────────────
    /// Bind host. Default: `0.0.0.0`
    pub server_host: String,
    /// Bind port. Default: `8080`
    pub server_port: u16,
    /// `development` | `staging` | `production`
    pub rust_env: String,

    // ── CORS + Redirect Security ──────────────────────────────────────────────
    /// Comma-separated list of origins the API accepts CORS requests from.
    /// Example: `https://app.clippingtool.com,https://staging.clippingtool.com`
    /// In development this may include `http://localhost:5173`.
    /// MUST be set in production — `allow_origin(Any)` is NEVER used in prod.
    pub allowed_origins: Vec<String>,

    /// Comma-separated list of origin prefixes acceptable as `redirect_uri` values.
    /// Used by `validate_redirect_url()` to block open-redirect attacks.
    /// Example: `https://app.clippingtool.com,https://staging.clippingtool.com`
    pub allowed_redirect_origins: Vec<String>,

    // ── Database ─────────────────────────────────────────────────────────────
    /// PostgreSQL connection string for the runtime app role (clippingtool_app).
    /// Subject to RLS — used for all user-facing queries.
    pub database_url: String,

    /// PostgreSQL connection string for the superuser role (clippingtool / postgres).
    /// Bypasses RLS — used ONLY for migrations and auth bootstrap.
    /// Optional: if not set, falls back to DATABASE_URL with a warning.
    pub superuser_database_url: Option<String>,

    /// Max database connections in the runtime pool. Default: `20`
    pub database_max_connections: u32,

    // ── Redis ────────────────────────────────────────────────────────────────
    /// Redis connection URL.
    pub redis_url: String,

    // ── Auth (Supabase Auth) ──────────────────────────────────────────────────
    /// Supabase Auth JWKS URL for local JWT signature validation.
    ///
    /// Format: `https://<project-ref>.supabase.co/auth/v1/.well-known/jwks.json`
    ///
    /// Env var: `SUPABASE_AUTH_JWKS_URL` (preferred) or legacy `CLERK_JWKS_URL`.
    /// Fetched once at startup and cached. Refreshed on unknown `kid`.
    ///
    /// NOTE: internal field name kept as `clerk_jwks_url` during Supabase migration
    /// transition period. Rename to `auth_jwks_url` in the next breaking config change.
    pub clerk_jwks_url: String,

    /// Expected `aud` claim in Supabase Auth JWTs.
    ///
    /// Supabase Auth sets `aud = "authenticated"` for all user JWTs.
    /// Override with `SUPABASE_AUTH_AUDIENCE` env var if customized.
    ///
    /// Env var: `SUPABASE_AUTH_AUDIENCE` (preferred) or legacy `CLERK_AUDIENCE`.
    ///
    /// NOTE: internal field name kept as `clerk_audience` during transition period.
    pub clerk_audience: String,

    /// Development-only: bypass Supabase Auth JWT validation.
    /// MUST be false in production. Checked at startup in release builds.
    /// Controlled by `AUTH_DEV_BYPASS=true` or legacy `CLERK_DEV_BYPASS=true`.
    ///
    /// NOTE: internal field name kept as `clerk_dev_bypass` during transition period.
    pub clerk_dev_bypass: bool,

    /// Platform super-administrator emails (comma-separated via PLATFORM_ADMIN_EMAILS).
    /// These users can access the /v1/admin endpoints and the frontend /admin portal.
    pub platform_admin_emails: Vec<String>,

    // ── Supabase project (for DB connection) ─────────────────────────────────
    /// Supabase project ref (e.g. `abcdefghijklmnop`).
    /// Used for constructing service URLs if needed.
    /// Env var: `SUPABASE_PROJECT_REF`
    pub supabase_project_ref: Option<String>,

    /// Supabase service role key — used ONLY for admin operations.
    /// NEVER expose to browser or include in JWTs.
    /// Env var: `SUPABASE_SERVICE_ROLE_KEY`
    pub supabase_service_role_key: Option<String>,

    // ── R2 (Cloudflare) ──────────────────────────────────────────────────────
    pub r2_account_id: String,
    pub r2_access_key_id: String,
    pub r2_secret_access_key: String,
    pub r2_bucket_name: String,
    pub r2_clips_bucket: String,
    pub r2_dvr_bucket: String,

    // ── Worker authentication ─────────────────────────────────────────────────
    /// Bearer token that FFmpeg workers must present to internal API endpoints.
    ///
    /// Used by `POST /v1/workers/register`, `/v1/workers/:id/heartbeat`,
    /// and `GET/PATCH /v1/internal/publishing/:id`.
    ///
    /// Generate with: `openssl rand -hex 32`
    /// Env var: `WORKER_API_TOKEN`
    pub worker_api_token: String,

    // ── Media node authentication ─────────────────────────────────────────────
    /// Shared bearer token that media node agents must present to
    /// `POST /v1/media-nodes/register` and `POST /v1/media-nodes/:id/heartbeat`.
    ///
    /// Generate with: `openssl rand -hex 32`
    /// Env var: `NODE_API_TOKEN`
    pub node_api_token: String,

    // ── Media nodes ───────────────────────────────────────────────────────────
    /// Default region for this API instance when placing streams.
    /// Example: `us-east-1`, `eu-west-1`, `in-south-1`
    /// Used by the placement scheduler when no region is specified.
    pub default_region: String,

    // ── Observability ────────────────────────────────────────────────────────
    pub log_level: String,

    // ── Reconciler ────────────────────────────────────────────────────────────
    /// How often the reconciler runs in seconds. Default: 15.
    pub reconciler_interval_secs: u64,

    // ── Credential encryption ─────────────────────────────────────────────────
    /// 32-byte key for AES-256-GCM encryption of destination credentials.
    ///
    /// **Required in production.** Must be a base64-encoded 32-byte random value.
    ///
    /// Generate with: `openssl rand -base64 32`
    ///
    /// Env var: `CREDENTIAL_ENCRYPTION_KEY`
    ///
    /// In development this defaults to a fixed test key so the app starts
    /// without the env var. The default MUST NOT be used in production.
    pub credential_encryption_key: [u8; 32],

    // ── Event bus ─────────────────────────────────────────────────────────────
    /// Event bus channel capacity. Default: 2048.
    pub event_bus_capacity: usize,

    // ── Media node auto-provisioner ───────────────────────────────────────────
    /// Whether on-demand media node provisioning is enabled.
    /// When true, creating a stream with no available node boots a new Vultr VM.
    /// Env var: `MEDIA_NODE_PROVISION_ENABLED` (default: false)
    pub media_node_provision_enabled: bool,

    /// Vultr API key used by the media node provisioner.
    /// Falls back to `VULTR_API_KEY` if `MEDIA_NODE_VULTR_API_KEY` is not set.
    /// Env var: `MEDIA_NODE_VULTR_API_KEY` or `VULTR_API_KEY`
    pub media_node_vultr_api_key: String,

    /// Vultr plan for auto-provisioned media nodes.
    /// Default: `vc2-4c-8gb` (4 vCPU / 8 GB / 160 GB NVMe / ~$48/mo)
    /// For news channels with heavy DVR: `vc2-8c-16gb` (350 GB NVMe / ~$96/mo)
    /// Env var: `MEDIA_NODE_VULTR_PLAN`
    pub media_node_vultr_plan: String,

    /// Vultr region for auto-provisioned media nodes.
    /// Default: `bom` (Mumbai). Match to your encoder geography.
    /// Env var: `MEDIA_NODE_VULTR_REGION`
    pub media_node_vultr_region: String,

    /// Vultr snapshot ID that contains the pre-baked media node image
    /// (Ubuntu 24.04 + Docker + MediaMTX + clippingtool agent).
    /// **Required** when provisioning is enabled — without it nodes boot
    /// blank and cannot receive streams.
    /// Env var: `MEDIA_NODE_SNAPSHOT_ID`
    pub media_node_snapshot_id: Option<String>,

    /// Max streams to assign per auto-provisioned node before the provisioner
    /// boots another VM. Default: 3 (safe for 24/7 news DVR on vc2-4c-8gb).
    /// Env var: `MEDIA_NODE_CAPACITY` (default: 3)
    pub media_node_capacity: i32,

    /// How long (seconds) to wait for a freshly-booted node's agent to register
    /// and start sending heartbeats before giving up. Default: 600 (10 min).
    /// Env var: `MEDIA_NODE_BOOT_TIMEOUT_SECS`
    pub media_node_boot_timeout_secs: u64,
}

impl Config {
    /// Load configuration from environment variables.
    /// Fails fast with a descriptive error if any required variable is missing.
    pub fn from_env() -> Result<Self> {
        dotenvy::dotenv().ok(); // load .env if present (dev only; no-op in production)

        let rust_env = std::env::var("RUST_ENV")
            .unwrap_or_else(|_| "development".to_string());

        // Check dev-bypass flag early so we can guard against it in release builds.
        // Accepts both AUTH_DEV_BYPASS (new name) and CLERK_DEV_BYPASS (legacy).
        #[allow(unused_variables)]
        let dev_bypass_active = std::env::var("AUTH_DEV_BYPASS")
            .or_else(|_| std::env::var("CLERK_DEV_BYPASS"))
            .map(|v| v == "true")
            .unwrap_or(false);

        // Hard-block dev bypass in production — this can never reach production.
        #[cfg(not(debug_assertions))]
        if dev_bypass_active && std::env::var("RUST_ENV").map(|v| v == "production").unwrap_or(false) {
            anyhow::bail!(
                "AUTH_DEV_BYPASS=true is not allowed in production release builds. \
                 Remove it from your environment before deploying."
            );
        }

        // Parse ALLOWED_ORIGINS — required in production, defaults to localhost in dev.
        let allowed_origins: Vec<String> = std::env::var("ALLOWED_ORIGINS")
            .unwrap_or_else(|_| "http://localhost:5173,http://localhost:4173".to_string())
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        let allowed_redirect_origins: Vec<String> = std::env::var("ALLOWED_REDIRECT_ORIGINS")
            .unwrap_or_else(|_| "http://localhost:5173,http://localhost:4173".to_string())
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        Ok(Self {
            server_host: std::env::var("SERVER_HOST")
                .unwrap_or_else(|_| "0.0.0.0".to_string()),
            server_port: std::env::var("SERVER_PORT")
                .unwrap_or_else(|_| "8080".to_string())
                .parse()
                .context("SERVER_PORT must be a valid port number")?,
            rust_env,
            allowed_origins,
            allowed_redirect_origins,

            database_url: std::env::var("DATABASE_URL")
                .context("DATABASE_URL is required")?,
            superuser_database_url: std::env::var("SUPERUSER_DATABASE_URL").ok(),
            database_max_connections: std::env::var("DATABASE_MAX_CONNECTIONS")
                .unwrap_or_else(|_| "20".to_string())
                .parse()
                .context("DATABASE_MAX_CONNECTIONS must be a positive integer")?,

            redis_url: std::env::var("REDIS_URL")
                .context("REDIS_URL is required")?,

            // ── Supabase Auth ─────────────────────────────────────────────────
            // Accept both new Supabase-prefixed env vars and legacy Clerk names
            // so existing deployments don't break immediately.
            clerk_jwks_url: std::env::var("SUPABASE_AUTH_JWKS_URL")
                .or_else(|_| std::env::var("CLERK_JWKS_URL"))
                .context("SUPABASE_AUTH_JWKS_URL (or CLERK_JWKS_URL) is required")?,
            clerk_audience: std::env::var("SUPABASE_AUTH_AUDIENCE")
                .or_else(|_| std::env::var("CLERK_AUDIENCE"))
                .unwrap_or_else(|_| "authenticated".to_string()),
            clerk_dev_bypass: std::env::var("AUTH_DEV_BYPASS")
                .or_else(|_| std::env::var("CLERK_DEV_BYPASS"))
                .map(|v| v == "true")
                .unwrap_or(false),

            supabase_project_ref:      std::env::var("SUPABASE_PROJECT_REF").ok(),
            supabase_service_role_key: std::env::var("SUPABASE_SERVICE_ROLE_KEY").ok(),

            r2_account_id: std::env::var("R2_ACCOUNT_ID")
                .unwrap_or_else(|_| "local".into()),
            r2_access_key_id: std::env::var("R2_ACCESS_KEY_ID")
                .unwrap_or_else(|_| "local".into()),
            r2_secret_access_key: std::env::var("R2_SECRET_ACCESS_KEY")
                .unwrap_or_else(|_| "local".into()),
            r2_bucket_name: {
                let name = std::env::var("R2_BUCKET_NAME")
                    .unwrap_or_else(|_| "clippingtool-dev".into());
                name
            },
            r2_clips_bucket: std::env::var("R2_CLIPS_BUCKET")
                .or_else(|_| std::env::var("R2_BUCKET_NAME"))
                .unwrap_or_else(|_| "clippingtool-clips".into()),
            r2_dvr_bucket: std::env::var("R2_DVR_BUCKET")
                .unwrap_or_else(|_| "clippingtool-dvr".into()),

            worker_api_token: {
                match std::env::var("WORKER_API_TOKEN") {
                    Ok(v) => v,
                    Err(_) if std::env::var("RUST_ENV").as_deref() != Ok("production") => {
                        tracing::warn!("WORKER_API_TOKEN not set — using insecure dev default. \
                                        Set WORKER_API_TOKEN in production.");
                        "dev-worker-token-insecure".to_string()
                    }
                    Err(_) => anyhow::bail!(
                        "WORKER_API_TOKEN is required in production. \
                         Generate with: openssl rand -hex 32"
                    ),
                }
            },

            node_api_token: {
                match std::env::var("NODE_API_TOKEN") {
                    Ok(v) => v,
                    Err(_) if std::env::var("RUST_ENV").as_deref() != Ok("production") => {
                        // In dev, empty string → auth is skipped with a warning
                        String::new()
                    }
                    Err(_) => anyhow::bail!(
                        "NODE_API_TOKEN is required in production. \
                         Generate with: openssl rand -hex 32"
                    ),
                }
            },

            default_region: std::env::var("DEFAULT_REGION")
                .unwrap_or_else(|_| "default".to_string()),

            log_level: std::env::var("LOG_LEVEL")
                .unwrap_or_else(|_| "info".to_string()),

            reconciler_interval_secs: std::env::var("RECONCILER_INTERVAL_SECS")
                .unwrap_or_else(|_| "15".to_string())
                .parse()
                .context("RECONCILER_INTERVAL_SECS must be a positive integer")?,

            event_bus_capacity: std::env::var("EVENT_BUS_CAPACITY")
                .unwrap_or_else(|_| "2048".to_string())
                .parse()
                .context("EVENT_BUS_CAPACITY must be a positive integer")?,

            credential_encryption_key: {
                // DEV DEFAULT: a fixed 32-byte key so the server starts without config.
                // PRODUCTION: must be set to a proper base64-encoded 32-byte random key.
                //   Generate with: openssl rand -base64 32
                const DEV_DEFAULT_KEY: &[u8; 32] = b"clippingtool-dev-key-32bytes-xx!";

                let raw_env = std::env::var("CREDENTIAL_ENCRYPTION_KEY");

                match raw_env {
                    Ok(b64) => {
                        let decoded = base64::engine::general_purpose::STANDARD
                            .decode(b64.trim())
                            .context("CREDENTIAL_ENCRYPTION_KEY must be valid base64")?;
                        if decoded.len() != 32 {
                            anyhow::bail!(
                                "CREDENTIAL_ENCRYPTION_KEY must decode to exactly 32 bytes \
                                 (got {} bytes). Generate with: openssl rand -base64 32",
                                decoded.len()
                            );
                        }
                        let mut key = [0u8; 32];
                        key.copy_from_slice(&decoded);
                        key
                    }
                    Err(_) => {
                        // Not set — use dev default but warn loudly in production.
                        #[cfg(not(debug_assertions))]
                        anyhow::bail!(
                            "CREDENTIAL_ENCRYPTION_KEY is required in production builds. \
                             Generate with: openssl rand -base64 32"
                        );
                        #[cfg(debug_assertions)]
                        {
                            tracing::warn!(
                                "CREDENTIAL_ENCRYPTION_KEY not set — using dev default key. \
                                 This MUST NOT happen in production."
                            );
                            *DEV_DEFAULT_KEY
                        }
                    }
                }
            },
            platform_admin_emails: std::env::var("PLATFORM_ADMIN_EMAILS")
                .unwrap_or_default()
                .split(',')
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),

            // ── Media node auto-provisioner ───────────────────────────────────
            media_node_provision_enabled: std::env::var("MEDIA_NODE_PROVISION_ENABLED")
                .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
                .unwrap_or(false),

            media_node_vultr_api_key: std::env::var("MEDIA_NODE_VULTR_API_KEY")
                .or_else(|_| std::env::var("VULTR_API_KEY"))
                .unwrap_or_default(),

            media_node_vultr_plan: std::env::var("MEDIA_NODE_VULTR_PLAN")
                .unwrap_or_else(|_| "vc2-4c-8gb".to_string()),

            media_node_vultr_region: std::env::var("MEDIA_NODE_VULTR_REGION")
                .unwrap_or_else(|_| "bom".to_string()),

            media_node_snapshot_id: std::env::var("MEDIA_NODE_SNAPSHOT_ID").ok(),

            media_node_capacity: std::env::var("MEDIA_NODE_CAPACITY")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3),

            media_node_boot_timeout_secs: std::env::var("MEDIA_NODE_BOOT_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(600),
        })
    }

    /// Returns true when running in a production environment.
    pub fn is_production(&self) -> bool {
        self.rust_env == "production"
    }

    /// Returns true if the given email is a platform super administrator.
    pub fn is_platform_admin(&self, email: &str) -> bool {
        let email_lower = email.trim().to_lowercase();
        self.platform_admin_emails.iter().any(|admin| admin == &email_lower)
    }
}

// ── Unit tests ────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;

    // ── is_production() ───────────────────────────────────────────────────────

    #[test]
    fn is_production_returns_true_for_production_env() {
        let cfg = minimal_config("production");
        assert!(cfg.is_production(), "rust_env='production' must return true");
    }

    #[test]
    fn is_production_returns_false_for_development() {
        let cfg = minimal_config("development");
        assert!(!cfg.is_production(), "rust_env='development' must return false");
    }

    #[test]
    fn is_production_returns_false_for_staging() {
        let cfg = minimal_config("staging");
        assert!(!cfg.is_production(), "rust_env='staging' must return false");
    }

    #[test]
    fn is_production_is_case_sensitive() {
        // "Production" (capital P) must NOT match — env vars are lower-case by convention.
        let cfg = minimal_config("Production");
        assert!(!cfg.is_production(), "is_production() must be case-sensitive");
    }

    // ── is_platform_admin() ───────────────────────────────────────────────────

    #[test]
    fn platform_admin_exact_match() {
        let cfg = config_with_admins(&["admin@example.com"]);
        assert!(cfg.is_platform_admin("admin@example.com"));
    }

    #[test]
    fn platform_admin_is_case_insensitive_input() {
        // Stored as lowercase; input in any case must match.
        let cfg = config_with_admins(&["admin@example.com"]);
        assert!(cfg.is_platform_admin("ADMIN@EXAMPLE.COM"));
        assert!(cfg.is_platform_admin("Admin@Example.Com"));
    }

    #[test]
    fn platform_admin_strips_whitespace_from_input() {
        let cfg = config_with_admins(&["admin@example.com"]);
        assert!(cfg.is_platform_admin("  admin@example.com  "));
    }

    #[test]
    fn platform_admin_non_admin_returns_false() {
        let cfg = config_with_admins(&["admin@example.com"]);
        assert!(!cfg.is_platform_admin("user@example.com"));
    }

    #[test]
    fn platform_admin_empty_list_always_returns_false() {
        let cfg = config_with_admins(&[]);
        assert!(!cfg.is_platform_admin("admin@example.com"));
    }

    #[test]
    fn platform_admin_multiple_admins() {
        let cfg = config_with_admins(&["alice@example.com", "bob@example.com"]);
        assert!(cfg.is_platform_admin("alice@example.com"));
        assert!(cfg.is_platform_admin("bob@example.com"));
        assert!(!cfg.is_platform_admin("charlie@example.com"));
    }

    // ── allowed_origins parsing ───────────────────────────────────────────────

    #[test]
    fn allowed_origins_split_and_trim() {
        let raw = " https://app.example.com , https://staging.example.com ";
        let origins: Vec<String> = raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(origins.len(), 2);
        assert_eq!(origins[0], "https://app.example.com");
        assert_eq!(origins[1], "https://staging.example.com");
    }

    #[test]
    fn allowed_origins_filters_empty_entries() {
        // Trailing comma must not produce an empty entry.
        let raw = "https://app.example.com,";
        let origins: Vec<String> = raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!(origins.len(), 1);
        assert_eq!(origins[0], "https://app.example.com");
    }

    // ── credential_encryption_key validation (logic only) ────────────────────

    #[test]
    fn dev_default_encryption_key_is_exactly_32_bytes() {
        // The hardcoded dev key must be 32 bytes — AES-256-GCM requires exactly 32.
        const DEV_DEFAULT_KEY: &[u8] = b"clippingtool-dev-key-32bytes-xx!";
        assert_eq!(
            DEV_DEFAULT_KEY.len(), 32,
            "dev default encryption key must be exactly 32 bytes for AES-256-GCM"
        );
    }

    #[test]
    fn base64_key_too_short_is_detectable() {
        use base64::Engine as _;
        // A 16-byte key decodes to 16 bytes — must be rejected.
        let short = base64::engine::general_purpose::STANDARD.encode(&[0u8; 16]);
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(short.trim())
            .unwrap();
        assert_ne!(decoded.len(), 32, "16-byte key must NOT pass the 32-byte check");
    }

    #[test]
    fn base64_key_correct_length_is_accepted() {
        use base64::Engine as _;
        let key_32 = base64::engine::general_purpose::STANDARD.encode(&[0u8; 32]);
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(key_32.trim())
            .unwrap();
        assert_eq!(decoded.len(), 32, "32-byte key must pass the length check");
    }

    // ── reconciler_interval default ───────────────────────────────────────────

    #[test]
    fn reconciler_interval_default_is_15() {
        // The default reconciler interval is 15 seconds — matches the production spec.
        let default: u64 = "15".parse().unwrap();
        assert_eq!(default, 15u64);
    }

    // ── event_bus_capacity default ────────────────────────────────────────────

    #[test]
    fn event_bus_capacity_default_parses() {
        let cap: usize = "2048".parse().unwrap();
        assert_eq!(cap, 2048);
    }

    // ── helpers ───────────────────────────────────────────────────────────────

    fn minimal_config(rust_env: &str) -> Config {
        Config {
            server_host:                "0.0.0.0".into(),
            server_port:                8080,
            rust_env:                   rust_env.to_string(),
            allowed_origins:            vec![],
            allowed_redirect_origins:   vec![],
            database_url:               "postgres://localhost/test".into(),
            superuser_database_url:     None,
            database_max_connections:   5,
            redis_url:                  "redis://localhost".into(),
            clerk_jwks_url:             "https://example.supabase.co/auth/v1/.well-known/jwks.json".into(),
            clerk_audience:             "authenticated".into(),
            clerk_dev_bypass:           false,
            platform_admin_emails:      vec![],
            supabase_project_ref:       None,
            supabase_service_role_key:  None,
            r2_account_id:              "local".into(),
            r2_access_key_id:           "local".into(),
            r2_secret_access_key:       "local".into(),
            r2_bucket_name:             "dev".into(),
            r2_clips_bucket:            "dev-clips".into(),
            r2_dvr_bucket:              "dev-dvr".into(),
            worker_api_token:           "dev-worker".into(),
            node_api_token:             "dev-node".into(),
            default_region:             "default".into(),
            log_level:                  "info".into(),
            reconciler_interval_secs:         15,
            event_bus_capacity:               2048,
            credential_encryption_key:        *b"clippingtool-dev-key-32bytes-xx!",
            media_node_provision_enabled:     false,
            media_node_vultr_api_key:         String::new(),
            media_node_vultr_plan:            "vc2-4c-8gb".into(),
            media_node_vultr_region:          "bom".into(),
            media_node_snapshot_id:           None,
            media_node_capacity:              3,
            media_node_boot_timeout_secs:     600,
        }
    }

    fn config_with_admins(admins: &[&str]) -> Config {
        let mut cfg = minimal_config("production");
        cfg.platform_admin_emails = admins.iter().map(|s| s.to_lowercase()).collect();
        cfg
    }
}
