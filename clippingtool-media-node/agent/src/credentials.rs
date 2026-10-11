//! Node-Local Credential Cache for Autonomous MediaMTX Ingest Authentication.
//!
//! Revision 2 eliminates per-connection HTTP callbacks to the central API.
//! Instead, stream credentials and SRT passphrases are synced to this local cache,
//! allowing the node to authenticate RTMP/SRT/WebRTC publishers autonomously even
//! during central control-plane outages.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::info;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CachedStreamCredential {
    pub stream_id: String,
    pub tenant_id: String,
    pub stream_key: String,
    pub srt_passphrase: Option<String>,
    pub is_active: bool,
    pub expires_at: Option<i64>,
}

#[derive(Clone)]
pub struct CredentialCache {
    path: PathBuf,
    entries: Arc<RwLock<HashMap<String, CachedStreamCredential>>>,
}

impl CredentialCache {
    /// Initialize cache from local disk file (creates if missing).
    pub fn new<P: AsRef<Path>>(path: P) -> Self {
        let p = path.as_ref().to_path_buf();
        let mut map = HashMap::new();

        if p.exists() {
            if let Ok(content) = std::fs::read_to_string(&p) {
                if let Ok(loaded) = serde_json::from_str::<Vec<CachedStreamCredential>>(&content) {
                    for cred in loaded {
                        map.insert(cred.stream_key.clone(), cred);
                    }
                }
            }
        }

        Self {
            path: p,
            entries: Arc::new(RwLock::new(map)),
        }
    }

    /// Open in-memory cache for testing.
    pub fn in_memory() -> Self {
        Self {
            path: PathBuf::from(":memory:"),
            entries: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Validate whether a stream key and optional SRT passphrase is valid.
    pub fn validate(&self, stream_key: &str, srt_passphrase: Option<&str>) -> Option<CachedStreamCredential> {
        let guard = self.entries.read().unwrap();
        let cred = guard.get(stream_key)?;

        if !cred.is_active {
            return None;
        }

        if let Some(exp) = cred.expires_at {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            if now > exp {
                return None;
            }
        }

        if let Some(expected_pass) = &cred.srt_passphrase {
            if let Some(provided) = srt_passphrase {
                if expected_pass != provided {
                    return None;
                }
            } else {
                return None;
            }
        }

        Some(cred.clone())
    }

    /// Sync updated credentials from control-plane heartbeat or config push.
    pub fn update_credentials(&self, creds: Vec<CachedStreamCredential>) -> Result<()> {
        let mut map = HashMap::new();
        for c in &creds {
            map.insert(c.stream_key.clone(), c.clone());
        }

        {
            let mut guard = self.entries.write().unwrap();
            *guard = map;
        }

        if self.path.to_string_lossy() != ":memory:" {
            let json = serde_json::to_string_pretty(&creds)?;
            let tmp = format!("{}.tmp", self.path.display());
            std::fs::write(&tmp, json)?;
            std::fs::rename(&tmp, &self.path)?;
        }

        info!(count = creds.len(), "credential cache synchronized");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_credential_cache_validation() {
        let cache = CredentialCache::in_memory();
        let cred = CachedStreamCredential {
            stream_id: "stream-1".into(),
            tenant_id: "org-1".into(),
            stream_key: "live_secret_key_123".into(),
            srt_passphrase: Some("passphrase123".into()),
            is_active: true,
            expires_at: None,
        };

        cache.update_credentials(vec![cred]).unwrap();

        // Valid stream key & correct passphrase
        let res = cache.validate("live_secret_key_123", Some("passphrase123"));
        assert!(res.is_some());
        assert_eq!(res.unwrap().stream_id, "stream-1");

        // Wrong passphrase
        let res_wrong_pass = cache.validate("live_secret_key_123", Some("wrongpass"));
        assert!(res_wrong_pass.is_none());

        // Missing passphrase when required
        let res_missing_pass = cache.validate("live_secret_key_123", None);
        assert!(res_missing_pass.is_none());

        // Unknown key
        let res_unknown = cache.validate("nonexistent_key", None);
        assert!(res_unknown.is_none());
    }
}
