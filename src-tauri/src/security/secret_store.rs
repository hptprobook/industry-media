use std::collections::HashMap;
use std::sync::Mutex;

use crate::core::{AppError, AppResult};

/// Abstraction over secure credential storage. Production uses the OS keychain
/// (macOS Keychain, Windows Credential Manager, Linux Secret Service).
///
/// Intended content: a master key for encrypting Telegram sessions / tokens (Phase 02-03).
/// Never log values passing through this trait.
pub trait SecretStore: Send + Sync {
    fn backend_name(&self) -> &'static str;
    fn get(&self, key: &str) -> AppResult<Option<String>>;
    fn set(&self, key: &str, value: &str) -> AppResult<()>;
    fn delete(&self, key: &str) -> AppResult<()>;
}

fn validate_key(key: &str) -> AppResult<()> {
    let ok = !key.is_empty()
        && key.len() <= 128
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'));
    if ok {
        Ok(())
    } else {
        Err(AppError::Validation("tên khóa bí mật không hợp lệ".into()))
    }
}

/// OS keychain-backed store. `service` namespaces all entries of this app.
pub struct KeyringSecretStore {
    service: String,
}

impl KeyringSecretStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, key: &str) -> AppResult<keyring::Entry> {
        validate_key(key)?;
        keyring::Entry::new(&self.service, key).map_err(map_keyring_err)
    }
}

fn map_keyring_err(err: keyring::Error) -> AppError {
    // keyring errors do not contain the secret value; keep only the kind for the UI.
    let kind = match &err {
        keyring::Error::PlatformFailure(_) => "platform failure",
        keyring::Error::NoStorageAccess(_) => "no storage access",
        keyring::Error::NoEntry => "no entry",
        keyring::Error::BadEncoding(_) => "bad encoding",
        keyring::Error::TooLong(_, _) => "value too long",
        keyring::Error::Invalid(_, _) => "invalid attribute",
        keyring::Error::Ambiguous(_) => "ambiguous entry",
        _ => "unknown",
    };
    tracing::warn!(kind, "keyring error");
    AppError::SecureStorage(kind.to_string())
}

impl SecretStore for KeyringSecretStore {
    fn backend_name(&self) -> &'static str {
        if cfg!(target_os = "macos") {
            "macOS Keychain"
        } else if cfg!(target_os = "windows") {
            "Windows Credential Manager"
        } else {
            "Secret Service"
        }
    }

    fn get(&self, key: &str) -> AppResult<Option<String>> {
        match self.entry(key)?.get_password() {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(map_keyring_err(e)),
        }
    }

    fn set(&self, key: &str, value: &str) -> AppResult<()> {
        self.entry(key)?
            .set_password(value)
            .map_err(map_keyring_err)
    }

    fn delete(&self, key: &str) -> AppResult<()> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(map_keyring_err(e)),
        }
    }
}

/// In-memory store for tests and environments without a keychain. Not persistent.
#[derive(Default)]
pub struct MemorySecretStore {
    inner: Mutex<HashMap<String, String>>,
}

impl SecretStore for MemorySecretStore {
    fn backend_name(&self) -> &'static str {
        "memory"
    }

    fn get(&self, key: &str) -> AppResult<Option<String>> {
        validate_key(key)?;
        Ok(self.inner.lock().expect("poisoned").get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> AppResult<()> {
        validate_key(key)?;
        self.inner
            .lock()
            .expect("poisoned")
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> AppResult<()> {
        validate_key(key)?;
        self.inner.lock().expect("poisoned").remove(key);
        Ok(())
    }
}

/// Write → read → delete a random probe value. Used by the "check secure storage" command.
pub fn probe(store: &dyn SecretStore) -> AppResult<()> {
    let key = "probe.healthcheck";
    let value = uuid::Uuid::new_v4().to_string();
    store.set(key, &value)?;
    let read = store.get(key)?;
    store.delete(key)?;
    if read.as_deref() != Some(value.as_str()) {
        return Err(AppError::SecureStorage("giá trị đọc lại không khớp".into()));
    }
    if store.get(key)?.is_some() {
        return Err(AppError::SecureStorage("không xóa được khóa thử".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_roundtrip_and_probe() {
        let s = MemorySecretStore::default();
        assert_eq!(s.get("a").unwrap(), None);
        s.set("a", "b").unwrap();
        assert_eq!(s.get("a").unwrap().as_deref(), Some("b"));
        s.delete("a").unwrap();
        assert_eq!(s.get("a").unwrap(), None);
        probe(&s).unwrap();
    }

    #[test]
    fn rejects_bad_keys() {
        let s = MemorySecretStore::default();
        assert!(s.set("", "x").is_err());
        assert!(s.set("a/b", "x").is_err());
        assert!(s.set(&"k".repeat(129), "x").is_err());
    }

    /// Touches the real OS keychain; run explicitly with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn os_keychain_probe() {
        let s = KeyringSecretStore::new("io.lencraft.industry-media-desktop.test");
        probe(&s).unwrap();
    }
}
