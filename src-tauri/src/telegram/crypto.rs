//! Authenticated encryption for the Telegram session file.
//!
//! Format: `b"IMS1" || nonce(12) || ChaCha20-Poly1305(ciphertext||tag)`. The 256-bit master key
//! lives in the OS keychain (never on disk, never logged). A fresh random nonce is used for every
//! write; the header is bound as associated data so a file cannot be repurposed for another format.

// generic-array 0.14 `from_slice` is deprecated only in favour of 1.x, which the RustCrypto AEAD
// crates do not use yet; there is no non-deprecated call for slices.
#![allow(deprecated)]

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

use super::error::{TelegramError, TelegramResult};
use crate::security::SecretStore;

const MAGIC: &[u8; 4] = b"IMS1";
const NONCE_LEN: usize = 12;
pub const MASTER_KEY_SECRET: &str = "telegram.session_key";

pub struct SessionCipher {
    cipher: ChaCha20Poly1305,
}

impl SessionCipher {
    pub fn new(key: &[u8; 32]) -> Self {
        Self {
            cipher: ChaCha20Poly1305::new(Key::from_slice(key)),
        }
    }

    pub fn encrypt(&self, plaintext: &[u8]) -> TelegramResult<Vec<u8>> {
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce)
            .map_err(|_| TelegramError::SessionStorage("không tạo được số ngẫu nhiên".into()))?;
        let ct = self
            .cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad: MAGIC,
                },
            )
            .map_err(|_| TelegramError::SessionStorage("mã hóa thất bại".into()))?;
        let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + ct.len());
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    /// Fails on a wrong key, a tampered/truncated file or an unknown format.
    pub fn decrypt(&self, blob: &[u8]) -> TelegramResult<Vec<u8>> {
        let bad = || TelegramError::SessionStorage("file phiên hỏng hoặc sai khóa".into());
        if blob.len() < MAGIC.len() + NONCE_LEN + 16 || &blob[..MAGIC.len()] != MAGIC {
            return Err(bad());
        }
        let (nonce, ct) = blob[MAGIC.len()..].split_at(NONCE_LEN);
        self.cipher
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: MAGIC,
                },
            )
            .map_err(|_| bad())
    }
}

/// Load the master key from the secret store, creating it on first use.
pub fn load_or_create_master_key(store: &dyn SecretStore) -> TelegramResult<[u8; 32]> {
    let map = |e: crate::core::AppError| TelegramError::SessionStorage(e.to_string());
    if let Some(existing) = store.get(MASTER_KEY_SECRET).map_err(map)? {
        if let Ok(bytes) = B64.decode(existing.trim()) {
            if let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice()) {
                return Ok(key);
            }
        }
        // A corrupt key cannot decrypt anything; fall through and replace it (old session is unreadable anyway).
        tracing::warn!("telegram master key invalid, regenerating");
    }
    let mut key = [0u8; 32];
    getrandom::fill(&mut key)
        .map_err(|_| TelegramError::SessionStorage("không tạo được khóa".into()))?;
    store
        .set(MASTER_KEY_SECRET, &B64.encode(key))
        .map_err(map)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::MemorySecretStore;

    #[test]
    fn roundtrip_and_no_plaintext() {
        let c = SessionCipher::new(&[7u8; 32]);
        let blob = c.encrypt(b"super-secret-auth-key").unwrap();
        assert!(!blob.windows(5).any(|w| w == b"super"));
        assert_eq!(c.decrypt(&blob).unwrap(), b"super-secret-auth-key");
        // nonce is random: same input, different output
        assert_ne!(blob, c.encrypt(b"super-secret-auth-key").unwrap());
    }

    #[test]
    fn wrong_key_tamper_and_truncation_fail() {
        let c = SessionCipher::new(&[1u8; 32]);
        let blob = c.encrypt(b"data").unwrap();
        assert!(SessionCipher::new(&[2u8; 32]).decrypt(&blob).is_err());
        let mut t = blob.clone();
        *t.last_mut().unwrap() ^= 1;
        assert!(c.decrypt(&t).is_err());
        let mut h = blob.clone();
        h[0] = b'X';
        assert!(c.decrypt(&h).is_err());
        assert!(c.decrypt(&blob[..10]).is_err());
        assert!(c.decrypt(&[]).is_err());
    }

    #[test]
    fn master_key_is_created_once_and_reused() {
        let store = MemorySecretStore::default();
        let a = load_or_create_master_key(&store).unwrap();
        let b = load_or_create_master_key(&store).unwrap();
        assert_eq!(a, b);
        store.set(MASTER_KEY_SECRET, "not-base64!!").unwrap();
        let c = load_or_create_master_key(&store).unwrap();
        assert_ne!(a, c);
    }
}
