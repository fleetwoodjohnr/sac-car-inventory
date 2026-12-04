//! Secrets kept in the operating system's keyring (Secret Service on Linux, Credential Manager
//! on Windows, Keychain on macOS), adapted from Simple Connect. Never in the database, backups,
//! the sync folder or the logs.
//!
//! `SAC_SECRET_STORE=memory` keeps them in memory only, for tests and machines with
//! no keyring (they're then gone when the app closes).

use crate::error::{AppError, AppResult};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const SERVICE: &str = "com.surrattauto.inventory";

pub trait Secrets: Send + Sync {
    fn get(&self, id: &str) -> AppResult<Option<String>>;
    fn set(&self, id: &str, secret: &str) -> AppResult<()>;
    fn delete(&self, id: &str) -> AppResult<()>;
}

fn keyring_error(e: impl std::fmt::Display) -> AppError {
    AppError::Other(format!("The system keyring isn't available ({e}). On Linux, GNOME Keyring or KWallet must be running."))
}

pub struct Keyring;

impl Keyring {
    fn connect() -> AppResult<()> {
        static READY: OnceLock<Result<(), String>> = OnceLock::new();
        READY
            .get_or_init(|| {
                #[cfg(target_os = "linux")]
                let store = zbus_secret_service_keyring_store::Store::new().map_err(|e| e.to_string())?;
                #[cfg(target_os = "windows")]
                let store = windows_native_keyring_store::Store::new().map_err(|e| e.to_string())?;
                #[cfg(not(any(target_os = "linux", target_os = "windows")))]
                let store: std::sync::Arc<keyring_core::CredentialStore> = return Err("no keyring on this system".to_string());
                keyring_core::set_default_store(store);
                Ok(())
            })
            .clone()
            .map_err(keyring_error)
    }

    fn entry(id: &str) -> AppResult<keyring_core::Entry> {
        Self::connect()?;
        // Keep Windows credentials on this computer instead of roaming with the profile.
        #[cfg(target_os = "windows")]
        let entry = keyring_core::Entry::new_with_modifiers(SERVICE, id, &HashMap::from([("persistence", "Local")]));
        #[cfg(not(target_os = "windows"))]
        let entry = keyring_core::Entry::new(SERVICE, id);
        entry.map_err(keyring_error)
    }
}

impl Secrets for Keyring {
    fn get(&self, id: &str) -> AppResult<Option<String>> {
        match Self::entry(id)?.get_password() {
            Ok(p) => Ok(Some(p)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(e) => Err(keyring_error(e)),
        }
    }
    fn set(&self, id: &str, secret: &str) -> AppResult<()> {
        Self::entry(id)?.set_password(secret).map_err(keyring_error)
    }
    fn delete(&self, id: &str) -> AppResult<()> {
        match Self::entry(id)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(e) => Err(keyring_error(e)),
        }
    }
}

#[derive(Default)]
pub struct Memory(Mutex<HashMap<String, String>>);

impl Secrets for Memory {
    fn get(&self, id: &str) -> AppResult<Option<String>> {
        Ok(self.0.lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned())
    }
    fn set(&self, id: &str, secret: &str) -> AppResult<()> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(id.into(), secret.into());
        Ok(())
    }
    fn delete(&self, id: &str) -> AppResult<()> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        Ok(())
    }
}

/// Fallback when no OS keyring is running (a Linux box without GNOME Keyring/KWallet): a JSON
/// file readable only by this user (mode 0600) in the app's data folder. Weaker than a keyring
/// (anyone who can read the user's files can read it), so the UI says which store is in use.
pub struct FileStore(std::path::PathBuf, Mutex<()>);

impl FileStore {
    pub fn new(path: std::path::PathBuf) -> Self {
        FileStore(path, Mutex::new(()))
    }
    fn load(&self) -> HashMap<String, String> {
        std::fs::read(&self.0).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn save(&self, m: &HashMap<String, String>) -> AppResult<()> {
        let tmp = self.0.with_extension("partial");
        {
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            let mut f = o.open(&tmp)?;
            std::io::Write::write_all(&mut f, &serde_json::to_vec(m)?)?;
            f.sync_all()?;
        }
        std::fs::rename(tmp, &self.0)?;
        Ok(())
    }
}

impl Secrets for FileStore {
    fn get(&self, id: &str) -> AppResult<Option<String>> {
        let _g = self.1.lock().unwrap_or_else(|e| e.into_inner());
        Ok(self.load().get(id).cloned())
    }
    fn set(&self, id: &str, secret: &str) -> AppResult<()> {
        let _g = self.1.lock().unwrap_or_else(|e| e.into_inner());
        let mut m = self.load();
        m.insert(id.into(), secret.into());
        self.save(&m)
    }
    fn delete(&self, id: &str) -> AppResult<()> {
        let _g = self.1.lock().unwrap_or_else(|e| e.into_inner());
        let mut m = self.load();
        m.remove(id);
        self.save(&m)
    }
}

/// The store this app uses and its name for the UI: the OS keyring, else the 0600 file
/// fallback; `SAC_SECRET_STORE=memory` keeps secrets in memory (tests).
pub fn store(root: &std::path::Path) -> (std::sync::Arc<dyn Secrets>, &'static str) {
    if std::env::var("SAC_SECRET_STORE").as_deref() == Ok("memory") {
        return (std::sync::Arc::new(Memory::default()), "memory");
    }
    match Keyring::connect() {
        Ok(()) => (std::sync::Arc::new(Keyring), "keyring"),
        Err(e) => {
            tracing::warn!("{e} Using the protected file store instead.");
            (std::sync::Arc::new(FileStore::new(root.join("secrets.json"))), "file")
        }
    }
}

impl<T: Secrets + ?Sized> Secrets for std::sync::Arc<T> {
    fn get(&self, id: &str) -> AppResult<Option<String>> {
        (**self).get(id)
    }
    fn set(&self, id: &str, secret: &str) -> AppResult<()> {
        (**self).set(id, secret)
    }
    fn delete(&self, id: &str) -> AppResult<()> {
        (**self).delete(id)
    }
}
