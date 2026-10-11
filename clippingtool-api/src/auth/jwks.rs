//! JWKS cache — fetches and caches Supabase Auth RS256 public keys.
//!
//! Supabase Auth publishes its signing keys at:
//!   `https://<project>.supabase.co/auth/v1/.well-known/jwks.json`
//!
//! This cache:
//! - Fetches the JWKS once at startup (URL from `SUPABASE_AUTH_JWKS_URL`)
//! - Stores keys by `kid` (key ID) in a DashMap for concurrent reads
//! - Refreshes automatically when a JWT arrives with an unknown `kid`
//! - Rate-limits refresh calls to prevent thundering-herd on unknown kids
//!
//! All JWT validation is done locally — zero Supabase API calls on the hot path.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use dashmap::DashMap;
use jsonwebtoken::{Algorithm, DecodingKey};
use serde::Deserialize;
use tokio::sync::Mutex;
use tracing::{debug, info, warn};

/// A cached RS256 public key, ready for JWT verification.
#[derive(Clone)]
pub struct CachedKey {
    pub decoding_key: DecodingKey,
    pub algorithm: Algorithm,
}

/// Thread-safe JWKS cache shared across all request handlers via `AppState`.
#[derive(Clone)]
pub struct JwksCache { // Note: Debug derived manually below — DashMap/Mutex don't auto-derive it
    /// kid → CachedKey
    keys: Arc<DashMap<String, CachedKey>>,
    /// URL of the JWKS endpoint
    jwks_url: String,
    /// HTTP client for fetching JWKS
    http: reqwest::Client,
    /// Guards against concurrent refresh calls (only one refresh at a time)
    refresh_lock: Arc<Mutex<Option<Instant>>>,
    /// Minimum interval between refreshes — prevents thundering herd on unknown kid
    refresh_cooldown: Duration,
}

impl std::fmt::Debug for JwksCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JwksCache")
            .field("jwks_url", &self.jwks_url)
            .field("keys_count", &self.keys.len())
            .finish()
    }
}

/// Raw JWKS response shape from Supabase Auth JWKS endpoint.
#[derive(Deserialize)]
struct JwksResponse {
    keys: Vec<Jwk>,
}

#[derive(Deserialize)]
struct Jwk {
    kty: String,
    kid: String,
    #[serde(rename = "use")]
    use_: Option<String>,
    alg: Option<String>,
    // RSA fields
    n: Option<String>,   // RSA modulus (base64url)
    e: Option<String>,   // RSA exponent (base64url)
    // EC fields
    crv: Option<String>, // EC curve (P-256, P-384, P-521)
    x: Option<String>,   // EC x coordinate (base64url)
    y: Option<String>,   // EC y coordinate (base64url)
}

impl JwksCache {
    /// Create a new cache. Does NOT fetch keys — call `initialize()` at startup.
    pub fn new(jwks_url: String) -> Self {
        Self {
            keys: Arc::new(DashMap::new()),
            jwks_url,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .build()
                .expect("failed to build JWKS HTTP client"),
            refresh_lock: Arc::new(Mutex::new(None)),
            refresh_cooldown: Duration::from_secs(30),
        }
    }

    /// Fetch JWKS at startup. Called once from `main.rs` before serving requests.
    pub async fn initialize(&self) -> Result<()> {
        info!(url = %self.jwks_url, "fetching Supabase Auth JWKS");
        self.fetch_and_cache().await?;
        info!(count = self.keys.len(), "Supabase Auth JWKS cached");
        Ok(())
    }

    /// Look up a key by `kid`. Returns `None` if not found.
    pub fn get(&self, kid: &str) -> Option<CachedKey> {
        self.keys.get(kid).map(|r| r.clone())
    }

    /// Attempt a refresh if the cooldown has passed.
    /// Returns true if a refresh was performed.
    pub async fn try_refresh(&self) -> Result<bool> {
        let mut last_refresh = self.refresh_lock.lock().await;

        if let Some(last) = *last_refresh {
            if last.elapsed() < self.refresh_cooldown {
                debug!("JWKS refresh skipped — cooldown active");
                return Ok(false);
            }
        }

        warn!("unknown JWT kid — refreshing Supabase Auth JWKS");
        self.fetch_and_cache().await?;
        *last_refresh = Some(Instant::now());
        Ok(true)
    }

    async fn fetch_and_cache(&self) -> Result<()> {
        let response: JwksResponse = self.http
            .get(&self.jwks_url)
            .send()
            .await
            .context("failed to fetch Supabase Auth JWKS")?
            .error_for_status()
            .context("Supabase Auth JWKS endpoint returned error")?
            .json()
            .await
            .context("failed to parse Supabase Auth JWKS response")?;

        let mut loaded = 0usize;
        for jwk in response.keys {
            if jwk.use_.as_deref() == Some("enc") {
                debug!(kid = %jwk.kid, "skipping encryption key");
                continue;
            }

            let (decoding_key, algorithm) = match jwk.kty.as_str() {
                "RSA" => {
                    let (n, e) = match (&jwk.n, &jwk.e) {
                        (Some(n), Some(e)) => (n.as_str(), e.as_str()),
                        _ => {
                            warn!(kid = %jwk.kid, "RSA JWK missing n or e — skipping");
                            continue;
                        }
                    };
                    let n_bytes = URL_SAFE_NO_PAD.decode(n)
                        .context("failed to decode JWK RSA modulus")?;
                    let e_bytes = URL_SAFE_NO_PAD.decode(e)
                        .context("failed to decode JWK RSA exponent")?;
                    let key = DecodingKey::from_rsa_raw_components(&n_bytes, &e_bytes);
                    let alg = match jwk.alg.as_deref().unwrap_or("RS256") {
                        "RS256" => Algorithm::RS256,
                        "RS384" => Algorithm::RS384,
                        "RS512" => Algorithm::RS512,
                        other => {
                            warn!(alg = %other, kid = %jwk.kid, "unsupported RSA algorithm — skipping");
                            continue;
                        }
                    };
                    (key, alg)
                }
                "EC" => {
                    let (x, y) = match (&jwk.x, &jwk.y) {
                        (Some(x), Some(y)) => (x.as_str(), y.as_str()),
                        _ => {
                            warn!(kid = %jwk.kid, "EC JWK missing x or y — skipping");
                            continue;
                        }
                    };
                    let alg = match jwk.alg.as_deref().unwrap_or("ES256") {
                        "ES256" => Algorithm::ES256,
                        "ES384" => Algorithm::ES384,
                        other => {
                            warn!(alg = %other, kid = %jwk.kid, "unsupported EC algorithm — skipping");
                            continue;
                        }
                    };
                    let key = DecodingKey::from_ec_components(x, y)
                        .context("failed to build EC decoding key")?;
                    (key, alg)
                }
                other => {
                    debug!(kid = %jwk.kid, kty = %other, "skipping unsupported key type");
                    continue;
                }
            };

            self.keys.insert(jwk.kid.clone(), CachedKey { decoding_key, algorithm });
            loaded += 1;
        }

        if loaded == 0 {
            bail!("Supabase Auth JWKS contained no usable signing keys");
        }

        Ok(())
    }
}
