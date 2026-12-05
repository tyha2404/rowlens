use std::collections::HashMap;
use std::sync::Mutex;

/// Where connection passwords are kept, keyed by connection id.
///
/// Implementations may block (keychain I/O); call them off the UI thread.
pub trait SecretStore: Send + Sync {
    fn get(&self, connection_id: &str) -> Result<Option<String>, String>;
    fn set(&self, connection_id: &str, password: &str) -> Result<(), String>;
    fn delete(&self, connection_id: &str) -> Result<(), String>;
}

/// The OS credential store: Secret Service on Linux, Keychain on macOS,
/// Credential Manager on Windows.
/// Keychain service used before the rename to Rowlens.
const LEGACY_SERVICE: &str = "tabula";

pub struct KeyringSecrets {
    service: String,
}

impl KeyringSecrets {
    pub fn new() -> Self {
        Self {
            service: "rowlens".into(),
        }
    }

    fn entry(&self, connection_id: &str) -> Result<keyring::Entry, String> {
        Self::entry_in(&self.service, connection_id)
    }

    fn entry_in(service: &str, connection_id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(service, &format!("connection:{connection_id}"))
            .map_err(|e| format!("keychain unavailable: {e}"))
    }

    /// Password saved by Tabula (the app's former name), if any.
    fn legacy_get(connection_id: &str) -> Option<String> {
        Self::entry_in(LEGACY_SERVICE, connection_id)
            .ok()?
            .get_password()
            .ok()
    }
}

impl Default for KeyringSecrets {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStore for KeyringSecrets {
    fn get(&self, connection_id: &str) -> Result<Option<String>, String> {
        match self.entry(connection_id)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => {
                let Some(p) = Self::legacy_get(connection_id) else {
                    return Ok(None);
                };
                // Copy it under the new name; keep the old one if that fails.
                if self.set(connection_id, &p).is_ok()
                    && let Ok(old) = Self::entry_in(LEGACY_SERVICE, connection_id)
                {
                    let _ = old.delete_credential();
                }
                Ok(Some(p))
            }
            Err(e) => Err(format!("cannot read password from keychain: {e}")),
        }
    }

    fn set(&self, connection_id: &str, password: &str) -> Result<(), String> {
        self.entry(connection_id)?
            .set_password(password)
            .map_err(|e| format!("cannot save password to keychain: {e}"))
    }

    fn delete(&self, connection_id: &str) -> Result<(), String> {
        if let Ok(old) = Self::entry_in(LEGACY_SERVICE, connection_id) {
            let _ = old.delete_credential();
        }
        match self.entry(connection_id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("cannot delete password from keychain: {e}")),
        }
    }
}

/// In-memory store, for tests and when no keychain is available.
#[derive(Default)]
pub struct MemorySecrets(Mutex<HashMap<String, String>>);

impl SecretStore for MemorySecrets {
    fn get(&self, connection_id: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(connection_id).cloned())
    }

    fn set(&self, connection_id: &str, password: &str) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .insert(connection_id.to_owned(), password.to_owned());
        Ok(())
    }

    fn delete(&self, connection_id: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(connection_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exercise(store: &dyn SecretStore) {
        let id = format!("test-{}", crate::new_id());
        assert_eq!(store.get(&id).unwrap(), None);
        store.set(&id, "s3cret").unwrap();
        assert_eq!(store.get(&id).unwrap().as_deref(), Some("s3cret"));
        store.set(&id, "changed").unwrap();
        assert_eq!(store.get(&id).unwrap().as_deref(), Some("changed"));
        store.delete(&id).unwrap();
        assert_eq!(store.get(&id).unwrap(), None);
        store.delete(&id).unwrap(); // deleting twice is fine
    }

    #[test]
    fn memory_store() {
        exercise(&MemorySecrets::default());
    }

    /// Touches the real OS keychain; run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn os_keychain() {
        exercise(&KeyringSecrets::new());
    }
}
