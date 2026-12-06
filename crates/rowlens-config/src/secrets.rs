use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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

const SECRETS_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct EncryptedFile {
    version: u32,
    nonce: String,
    ciphertext: String,
}

struct FileSecretsInner {
    data_path: PathBuf,
    key_path: PathBuf,
    /// Mixed into the encryption key, so a copy of the config folder (a
    /// backup, synced dotfiles) cannot be read on another computer.
    machine_id: Option<Vec<u8>>,
    loaded: bool,
    entries: HashMap<String, String>,
}

/// Encrypted local secret store (`secrets.enc` + `.secrets.key` in the config
/// dir), used on macOS instead of the Keychain: the Keychain ties each item to
/// the exact build that saved it, so an ad-hoc signed app would ask for the
/// login password after every update.
///
/// The key is the random `.secrets.key` mixed with this computer's hardware
/// id. Both files are owner-only (0600). This protects against copies of the
/// folder, not against other programs running as the same user.
pub struct FileSecrets(Mutex<FileSecretsInner>);

impl FileSecrets {
    pub fn new() -> Self {
        Self::with_machine_id(crate::config_dir(), machine_id())
    }

    pub fn in_dir(dir: impl AsRef<Path>) -> Self {
        Self::with_machine_id(dir, machine_id())
    }

    fn with_machine_id(dir: impl AsRef<Path>, machine_id: Option<Vec<u8>>) -> Self {
        let dir = dir.as_ref();
        Self(Mutex::new(FileSecretsInner {
            data_path: dir.join("secrets.enc"),
            key_path: dir.join(".secrets.key"),
            machine_id,
            loaded: false,
            entries: HashMap::new(),
        }))
    }

    /// The AES key: SHA-256 of a label, the random file key and the machine id.
    fn derive(file_key: &[u8; 32], machine_id: Option<&[u8]>) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(b"rowlens-secrets-v1\0");
        h.update(file_key);
        h.update(machine_id.unwrap_or_default());
        h.finalize().into()
    }

    /// The file key, or `None` when there is no key file yet.
    fn read_key(key_path: &Path) -> Result<Option<[u8; 32]>, String> {
        match fs::read(key_path) {
            Ok(bytes) => {
                let raw = B64
                    .decode(bytes.trim_ascii())
                    .map_err(|e| format!("invalid secret key {}: {e}", key_path.display()))?;
                let key: [u8; 32] = raw
                    .try_into()
                    .map_err(|_| format!("invalid secret key length in {}", key_path.display()))?;
                Ok(Some(key))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("cannot read {}: {e}", key_path.display())),
        }
    }

    fn read_or_create_key(key_path: &Path) -> Result<[u8; 32], String> {
        if let Some(key) = Self::read_key(key_path)? {
            return Ok(key);
        }
        let mut key = [0u8; 32];
        rand::fill(&mut key);
        crate::store::write_atomic(key_path, &B64.encode(key)).map_err(|e| e.to_string())?;
        Ok(key)
    }

    /// Decrypt `text`; `Ok(None)` when it cannot be read with this key on
    /// this computer (key file lost, or the folder came from another Mac).
    fn decrypt(
        inner: &FileSecretsInner,
        text: &str,
    ) -> Result<Option<HashMap<String, String>>, String> {
        let file: EncryptedFile = match serde_json::from_str(text) {
            Ok(f) => f,
            Err(_) => return Ok(None),
        };
        if file.version > SECRETS_VERSION {
            return Err(format!(
                "{} was written by a newer Rowlens (version {})",
                inner.data_path.display(),
                file.version
            ));
        }
        let Some(file_key) = Self::read_key(&inner.key_path)? else {
            return Ok(None);
        };
        let key = Self::derive(&file_key, inner.machine_id.as_deref());
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| format!("invalid key: {e}"))?;
        let (Ok(nonce), Ok(ciphertext)) = (B64.decode(&file.nonce), B64.decode(&file.ciphertext))
        else {
            return Ok(None);
        };
        let Ok(nonce) = <[u8; 12]>::try_from(nonce) else {
            return Ok(None);
        };
        let Ok(plain) = cipher.decrypt(&Nonce::from(nonce), ciphertext.as_ref()) else {
            return Ok(None);
        };
        Ok(serde_json::from_slice(&plain).ok())
    }

    fn ensure_loaded(inner: &mut FileSecretsInner) -> Result<(), String> {
        if inner.loaded {
            return Ok(());
        }
        let text = match fs::read_to_string(&inner.data_path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                inner.loaded = true;
                return Ok(());
            }
            Err(e) => return Err(format!("cannot read {}: {e}", inner.data_path.display())),
        };
        match Self::decrypt(inner, &text)? {
            Some(entries) => inner.entries = entries,
            None => {
                // Unreadable for good: set it aside instead of failing every
                // save from now on. Saved passwords must be entered again.
                let mut bak = inner.data_path.as_os_str().to_owned();
                bak.push(".bak");
                tracing::warn!(
                    "{} cannot be decrypted on this computer; moved aside, saved passwords must be entered again",
                    inner.data_path.display()
                );
                let _ = fs::rename(&inner.data_path, PathBuf::from(bak));
            }
        }
        inner.loaded = true;
        Ok(())
    }

    fn save(inner: &FileSecretsInner) -> Result<(), String> {
        let file_key = Self::read_or_create_key(&inner.key_path)?;
        let key = Self::derive(&file_key, inner.machine_id.as_deref());
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|e| format!("invalid key: {e}"))?;
        let mut nonce = [0u8; 12];
        rand::fill(&mut nonce);
        let plain =
            serde_json::to_vec(&inner.entries).map_err(|e| format!("serialize secrets: {e}"))?;
        let ciphertext = cipher
            .encrypt(&Nonce::from(nonce), plain.as_ref())
            .map_err(|e| format!("encrypt secrets: {e}"))?;
        let payload = EncryptedFile {
            version: SECRETS_VERSION,
            nonce: B64.encode(nonce),
            ciphertext: B64.encode(ciphertext),
        };
        let json = serde_json::to_string(&payload).map_err(|e| format!("encode secrets: {e}"))?;
        crate::store::write_atomic(&inner.data_path, &json).map_err(|e| e.to_string())
    }
}

impl Default for FileSecrets {
    fn default() -> Self {
        Self::new()
    }
}

impl SecretStore for FileSecrets {
    fn get(&self, connection_id: &str) -> Result<Option<String>, String> {
        let mut inner = self.0.lock().unwrap();
        Self::ensure_loaded(&mut inner)?;
        Ok(inner.entries.get(connection_id).cloned())
    }

    fn set(&self, connection_id: &str, password: &str) -> Result<(), String> {
        let mut inner = self.0.lock().unwrap();
        Self::ensure_loaded(&mut inner)?;
        inner
            .entries
            .insert(connection_id.to_owned(), password.to_owned());
        Self::save(&inner)
    }

    fn delete(&self, connection_id: &str) -> Result<(), String> {
        let mut inner = self.0.lock().unwrap();
        Self::ensure_loaded(&mut inner)?;
        if inner.entries.remove(connection_id).is_some() {
            Self::save(&inner)?;
        }
        Ok(())
    }
}

/// This computer's hardware id (macOS `IOPlatformUUID`, Linux machine-id).
fn machine_id() -> Option<Vec<u8>> {
    static ID: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    ID.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            let out = std::process::Command::new("/usr/sbin/ioreg")
                .args(["-rd1", "-c", "IOPlatformExpertDevice"])
                .output()
                .ok()?;
            let text = String::from_utf8_lossy(&out.stdout);
            let line = text.lines().find(|l| l.contains("\"IOPlatformUUID\""))?;
            let uuid = line.rsplit('"').nth(1)?.trim();
            (!uuid.is_empty()).then(|| uuid.as_bytes().to_vec())
        }
        #[cfg(not(target_os = "macos"))]
        {
            fs::read_to_string("/etc/machine-id")
                .ok()
                .map(|s| s.trim().as_bytes().to_vec())
                .filter(|v| !v.is_empty())
        }
    })
    .clone()
}

/// Where passwords were kept before (read-only, never written).
pub trait LegacySecrets: Send + Sync {
    fn peek(&self, connection_id: &str) -> Result<Option<String>, String>;
}

impl LegacySecrets for KeyringSecrets {
    /// Reads the Keychain without writing to it, so moving a password costs
    /// at most the one prompt of reading it.
    fn peek(&self, connection_id: &str) -> Result<Option<String>, String> {
        match self.entry(connection_id)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring::Error::NoEntry) => Ok(Self::legacy_get(connection_id)),
            Err(e) => Err(format!("cannot read password from keychain: {e}")),
        }
    }
}

impl LegacySecrets for MemorySecrets {
    fn peek(&self, connection_id: &str) -> Result<Option<String>, String> {
        self.get(connection_id)
    }
}

/// `primary`, filled on first use from `legacy` (each secret moves once,
/// when it is first needed). The old copy is left where it was: deleting it
/// could prompt again.
pub struct MigratingSecrets<P, L> {
    primary: P,
    legacy: L,
}

impl<P: SecretStore, L: LegacySecrets> MigratingSecrets<P, L> {
    pub fn new(primary: P, legacy: L) -> Self {
        Self { primary, legacy }
    }
}

impl<P: SecretStore, L: LegacySecrets> SecretStore for MigratingSecrets<P, L> {
    fn get(&self, connection_id: &str) -> Result<Option<String>, String> {
        if let Some(p) = self.primary.get(connection_id)? {
            return Ok(Some(p));
        }
        match self.legacy.peek(connection_id) {
            Ok(Some(p)) => {
                if let Err(e) = self.primary.set(connection_id, &p) {
                    tracing::warn!("cannot move a saved secret: {e}");
                }
                Ok(Some(p))
            }
            Ok(None) => Ok(None),
            // A missing or locked keychain must not break connecting.
            Err(e) => {
                tracing::warn!("{e}");
                Ok(None)
            }
        }
    }

    fn set(&self, connection_id: &str, password: &str) -> Result<(), String> {
        self.primary.set(connection_id, password)
    }

    fn delete(&self, connection_id: &str) -> Result<(), String> {
        self.primary.delete(connection_id)
    }
}

/// The app's one secret store (every caller must share it: [`FileSecrets`]
/// caches the file, and two instances would overwrite each other's saves).
///
/// macOS: the encrypted file, filled from the Keychain on first use, so
/// updates never ask for the login password. Elsewhere: the OS credential
/// store, which does not ask again after an update.
pub fn shared_secret_store() -> Arc<dyn SecretStore> {
    static STORE: OnceLock<Arc<dyn SecretStore>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            if cfg!(target_os = "macos") {
                Arc::new(MigratingSecrets::new(
                    FileSecrets::new(),
                    KeyringSecrets::new(),
                ))
            } else {
                Arc::new(KeyringSecrets::new())
            }
        })
        .clone()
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

    #[test]
    fn file_secrets_round_trip_and_persist() {
        let dir = tempfile::tempdir().unwrap();
        let store = FileSecrets::in_dir(dir.path());
        exercise(&store);

        store.set("conn-1", "pw-1").unwrap();
        let reloaded = FileSecrets::in_dir(dir.path());
        assert_eq!(reloaded.get("conn-1").unwrap().as_deref(), Some("pw-1"));
        let raw = fs::read_to_string(dir.path().join("secrets.enc")).unwrap();
        assert!(!raw.contains("pw-1"), "plaintext secret leaked on disk");
    }

    #[test]
    fn file_secrets_from_another_computer_are_set_aside_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let here = FileSecrets::with_machine_id(dir.path(), Some(b"mac-a".to_vec()));
        here.set("c", "pw").unwrap();
        let there = FileSecrets::with_machine_id(dir.path(), Some(b"mac-b".to_vec()));
        assert_eq!(there.get("c").unwrap(), None);
        assert!(dir.path().join("secrets.enc.bak").exists());
        // Saving works again afterwards.
        there.set("c", "new").unwrap();
        let again = FileSecrets::with_machine_id(dir.path(), Some(b"mac-b".to_vec()));
        assert_eq!(again.get("c").unwrap().as_deref(), Some("new"));
    }

    #[test]
    fn file_secrets_survive_a_lost_key_file() {
        let dir = tempfile::tempdir().unwrap();
        FileSecrets::with_machine_id(dir.path(), None)
            .set("c", "pw")
            .unwrap();
        fs::remove_file(dir.path().join(".secrets.key")).unwrap();
        let store = FileSecrets::with_machine_id(dir.path(), None);
        assert_eq!(store.get("c").unwrap(), None);
        store.set("c", "pw2").unwrap();
        assert_eq!(store.get("c").unwrap().as_deref(), Some("pw2"));
    }

    #[test]
    fn migrating_store_moves_each_secret_once_and_leaves_the_old_copy() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = MemorySecrets::default();
        legacy.set("old", "pw").unwrap();
        let store = MigratingSecrets::new(FileSecrets::with_machine_id(dir.path(), None), legacy);
        exercise(&store);
        assert_eq!(store.get("old").unwrap().as_deref(), Some("pw"));
        assert_eq!(store.primary.get("old").unwrap().as_deref(), Some("pw"));
        // Not deleted from the old store (that could prompt on macOS).
        assert_eq!(store.legacy.peek("old").unwrap().as_deref(), Some("pw"));
        assert_eq!(store.get("missing").unwrap(), None);
    }

    /// Touches the real OS keychain; run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn os_keychain() {
        exercise(&KeyringSecrets::new());
    }
}
