//! Credential encryption — AES-256-GCM.
//!
//! Used to encrypt sensitive destination credentials (RTMP URLs, stream keys)
//! before storing them in PostgreSQL. Encrypted values are base64-encoded
//! ciphertext that includes the 12-byte nonce prepended to the GCM tag+ciphertext:
//!
//! ```text
//! stored_value = base64( nonce_12_bytes || ciphertext_with_gcm_tag )
//! ```
//!
//! # Key management
//!
//! The 32-byte AES-256 key is loaded from `CREDENTIAL_ENCRYPTION_KEY` (base64).
//! See `config.rs` for parsing and validation.
//!
//! # Security properties
//!
//! - AES-256-GCM provides authenticated encryption — ciphertext tampering is
//!   detected and rejected.
//! - Each encryption call generates a fresh 12-byte random nonce (96-bit IV),
//!   so encrypting the same plaintext twice produces different ciphertext.
//! - The nonce is stored alongside the ciphertext (prepended) so decryption
//!   only needs the key.
//!
//! # Usage
//!
//! ```rust,ignore
//! use crate::crypto::{encrypt_credential, decrypt_credential};
//!
//! let key: [u8; 32] = state.config.credential_encryption_key;
//! let ciphertext = encrypt_credential(&key, "rtmps://live.youtube.com/live2/my-key")?;
//! // ciphertext is a base64 string stored in PostgreSQL
//!
//! let plaintext = decrypt_credential(&key, &ciphertext)?;
//! // plaintext == "rtmps://live.youtube.com/live2/my-key"
//! ```

use aes_gcm::{
    aead::{Aead, AeadCore, KeyInit, OsRng},
    Aes256Gcm, Nonce,
};
use anyhow::{Context, Result};
use base64::Engine as _;

/// Encrypt a plaintext credential string using AES-256-GCM.
///
/// Returns a base64-encoded string containing:
///   `nonce (12 bytes) || ciphertext+tag`
///
/// The nonce is randomly generated — calling this twice with the same input
/// produces different output.
pub fn encrypt_credential(key: &[u8; 32], plaintext: &str) -> Result<String> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .context("AES-256-GCM: invalid key length (must be 32 bytes)")?;

    // Fresh random 96-bit nonce for every encryption
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);

    let ciphertext = cipher
        .encrypt(&nonce, plaintext.as_bytes())
        .map_err(|e| anyhow::anyhow!("AES-256-GCM encrypt failed: {}", e))?;

    // Prepend nonce to ciphertext, then base64-encode the whole thing
    let mut combined = Vec::with_capacity(12 + ciphertext.len());
    combined.extend_from_slice(&nonce);
    combined.extend_from_slice(&ciphertext);

    Ok(base64::engine::general_purpose::STANDARD.encode(&combined))
}

/// Decrypt a credential previously encrypted by `encrypt_credential`.
///
/// Expects a base64-encoded string containing `nonce (12 bytes) || ciphertext+tag`.
///
/// Returns the original plaintext, or an error if the ciphertext has been
/// tampered with, the key is wrong, or the format is invalid.
pub fn decrypt_credential(key: &[u8; 32], encoded: &str) -> Result<String> {
    let combined = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .context("credential decrypt: invalid base64")?;

    if combined.len() < 12 {
        anyhow::bail!("credential decrypt: ciphertext too short (< 12 bytes)");
    }

    let (nonce_bytes, ciphertext) = combined.split_at(12);
    let nonce = Nonce::from_slice(nonce_bytes);

    let cipher = Aes256Gcm::new_from_slice(key)
        .context("AES-256-GCM: invalid key length")?;

    let plaintext_bytes = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| anyhow::anyhow!(
            "AES-256-GCM decrypt failed — key mismatch or ciphertext tampered"
        ))?;

    String::from_utf8(plaintext_bytes)
        .context("credential decrypt: plaintext is not valid UTF-8")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_encryption() {
        let key: [u8; 32] = *b"test-key-32-bytes-exactly-padded";
        let plaintext = "rtmps://live.youtube.com/live2/super-secret-stream-key";

        let encrypted = encrypt_credential(&key, plaintext).expect("encrypt failed");
        let decrypted = decrypt_credential(&key, &encrypted).expect("decrypt failed");

        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn nonce_is_fresh_each_call() {
        let key: [u8; 32] = *b"test-key-32-bytes-exactly-padded";
        let plaintext = "same-input";

        let enc1 = encrypt_credential(&key, plaintext).unwrap();
        let enc2 = encrypt_credential(&key, plaintext).unwrap();

        // Different nonces → different ciphertext
        assert_ne!(enc1, enc2);
    }

    #[test]
    fn wrong_key_fails() {
        let key:     [u8; 32] = *b"correct-key-32-bytes-exactly-pa!";
        let bad_key: [u8; 32] = *b"wrong-key-32-bytes-exactly-padd!";

        let enc = encrypt_credential(&key, "secret").unwrap();
        let result = decrypt_credential(&bad_key, &enc);

        assert!(result.is_err(), "should fail with wrong key");
    }

    #[test]
    fn tampered_ciphertext_fails() {
        let key: [u8; 32] = *b"correct-key-32-bytes-exactly-pa!";
        let enc = encrypt_credential(&key, "secret").unwrap();

        // Flip the last byte of the base64-decoded ciphertext
        let mut raw = base64::engine::general_purpose::STANDARD.decode(&enc).unwrap();
        let last = raw.last_mut().unwrap();
        *last ^= 0xFF;
        let tampered = base64::engine::general_purpose::STANDARD.encode(&raw);

        let result = decrypt_credential(&key, &tampered);
        assert!(result.is_err(), "should fail with tampered ciphertext");
    }
}
