//! The vault while ScreenVault runs (see `screenvault_core::vault`): its key, kept in memory only while it
//! is open, and forgotten after a few minutes without use or when the window closes.

use screenvault_core::crypto::Key;
use screenvault_core::{Error, Result};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// Without use for this long, the vault locks itself.
const AUTO_LOCK: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub struct Open {
    key: Mutex<Option<(Key, Instant)>>,
    /// Readable originals left elsewhere by the last move into the vault, which the user may delete.
    originals: Mutex<Vec<PathBuf>>,
}

impl Open {
    pub fn set(&self, key: Key) {
        *self.key.lock().unwrap() = Some((key, Instant::now()));
    }

    pub fn is_open(&self) -> bool {
        self.key.lock().unwrap().is_some()
    }

    /// Runs `f` with the key, if the vault is open. Each use keeps it open a while longer.
    pub fn with<T>(&self, f: impl FnOnce(&Key) -> Result<T>) -> Result<T> {
        let mut guard = self.key.lock().unwrap();
        let Some((key, used)) = guard.as_mut() else { return Err(Error::Invalid("The vault is locked.".into())) };
        *used = Instant::now();
        f(key)
    }

    /// Returns whether it was open.
    pub fn close(&self) -> bool {
        self.originals.lock().unwrap().clear();
        self.key.lock().unwrap().take().is_some()
    }

    pub fn remember_originals(&self, paths: Vec<PathBuf>) {
        *self.originals.lock().unwrap() = paths;
    }

    /// Of `asked`, those the last move left behind, and forgets them.
    pub fn take_originals(&self, asked: &[PathBuf]) -> Vec<PathBuf> {
        let mut kept = self.originals.lock().unwrap();
        let (chosen, rest): (Vec<PathBuf>, Vec<PathBuf>) = kept.drain(..).partition(|p| asked.contains(p));
        *kept = rest;
        chosen
    }

    fn idle_for(&self) -> Option<Duration> {
        self.key.lock().unwrap().as_ref().map(|(_, used)| used.elapsed())
    }
}

/// Where its encrypted files are: next to the library.
pub fn folder(app: &AppHandle) -> Result<PathBuf> {
    Ok(crate::data_dir(app).map_err(|e| Error::Invalid(e.to_string()))?.join("Vault"))
}

/// Locks the vault and tells the windows.
pub fn lock(app: &AppHandle) {
    if app.state::<crate::Vault>().locked.close() {
        let _ = app.emit("vault-locked", ());
    }
}

/// Locks it after a while without use.
pub fn watch(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(15));
        if app.state::<crate::Vault>().locked.idle_for().is_some_and(|d| d > AUTO_LOCK) {
            lock(&app);
        }
    });
}
