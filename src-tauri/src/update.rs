//! Looking for a newer ScreenVault, and installing it when the user says so.
//!
//! The only address asked is the `latest.json` of the project's newest GitHub release (see
//! `tauri.conf.json`). Nothing about the user or their pictures is sent. A new version is installed only if
//! it carries a signature made with the project's private key, and only if that signature names the version
//! that is announced, so that an old version cannot be passed off as a new one.

use crate::{editor, print_screen, Vault};
use screenvault_core::{now_ms, Error, Result};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

/// ScreenVault may run for weeks from the tray; then it looks again when its window is opened after this.
const AGAIN_AFTER: i64 = 24 * 3_600_000;

#[derive(Default)]
pub struct Updates {
    /// Looked for since ScreenVault was started.
    looked: AtomicBool,
    found: Mutex<Option<Update>>,
    /// The user said "Later" in this run.
    later: AtomicBool,
    installing: AtomicBool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub version: String,
    pub current: String,
    /// What is new, as written in the release. Plain text: it comes from the internet.
    pub notes: String,
}

fn describe(update: &Update) -> Found {
    // What is new in the last few versions (see scripts/release.mjs), with room to spare.
    let notes: String = update.body.as_deref().unwrap_or_default().trim().chars().take(8_000).collect();
    Found { version: update.version.clone(), current: update.current_version.clone(), notes }
}

/// Looks for a newer version. Without `asked`, only if that is switched on and has not happened lately, and
/// quietly: without the internet there is simply nothing new. The answer is also sent as `update-found`.
pub async fn check(app: &AppHandle, asked: bool) -> Result<Option<Found>> {
    let vault = app.state::<Vault>();
    let updates = &vault.updates;
    let settings = vault.pipeline.settings();
    if !asked {
        if !settings.check_updates {
            return Ok(None);
        }
        let recent = now_ms() - settings.update_checked < AGAIN_AFTER;
        if updates.looked.load(Ordering::Acquire) && recent {
            // Already known: offered again unless the user has answered.
            let found = updates.found.lock().unwrap().as_ref().map(describe);
            let wanted = !updates.later.load(Ordering::Acquire);
            return Ok(found.filter(|f| wanted && f.version != settings.update_skipped));
        }
    }
    updates.looked.store(true, Ordering::Release);
    let looked = async {
        let updater = app.updater_builder().timeout(Duration::from_secs(30)).build()?;
        updater.check().await
    };
    let update = match looked.await {
        Ok(update) => update,
        Err(e) if asked => return Err(Error::Invalid(format!("ScreenVault could not look for updates: {e}"))),
        Err(e) => {
            eprintln!("looking for updates: {e}");
            return Ok(None);
        }
    };
    let mut settings = vault.pipeline.settings();
    settings.update_checked = now_ms();
    let _ = vault.pipeline.update_settings(settings.clone());
    let found = update.as_ref().map(describe);
    *updates.found.lock().unwrap() = update;
    let skipped = found.as_ref().is_some_and(|f| f.version == settings.update_skipped);
    if asked {
        updates.later.store(false, Ordering::Release);
    }
    let found = found.filter(|_| asked || !skipped && !updates.later.load(Ordering::Acquire));
    if let Some(f) = &found {
        let _ = app.emit("update-found", f.clone());
    }
    Ok(found)
}

/// "Later": not again until ScreenVault is started anew. "Skip": not this version, ever.
pub fn answer(app: &AppHandle, skip: bool) -> Result<()> {
    let vault = app.state::<Vault>();
    vault.updates.later.store(true, Ordering::Release);
    if skip {
        let version = vault.updates.found.lock().unwrap().as_ref().map(|u| u.version.clone());
        let mut settings = vault.pipeline.settings();
        settings.update_skipped = version.unwrap_or_default();
        vault.pipeline.update_settings(settings)?;
    }
    Ok(())
}

/// Downloads the version that was found and installs it. ScreenVault ends meanwhile and starts again.
/// `update-progress` reports the download in percent.
pub async fn install(app: &AppHandle) -> Result<()> {
    if crate::portable::on() {
        // The installer would put a second, installed ScreenVault next to it.
        return Err(Error::Invalid("The portable ScreenVault is updated by downloading the new zip.".into()));
    }
    let vault = app.state::<Vault>();
    // What is being recorded or saved exists nowhere else yet.
    let busy = vault.session.lock().unwrap().is_some()
        || vault.capturing.load(Ordering::Acquire)
        || vault.saving.load(Ordering::Acquire) > 0;
    if busy {
        return Err(Error::Invalid("Finish the recording or capture first, then try again.".into()));
    }
    let Some(update) = vault.updates.found.lock().unwrap().clone() else {
        return Err(Error::Invalid("There is no update to install.".into()));
    };
    if vault.updates.installing.swap(true, Ordering::AcqRel) {
        return Ok(());
    }
    let result = download_and_install(app, &update).await;
    // Only reached if it did not work: a successful installation ends ScreenVault.
    vault.updates.installing.store(false, Ordering::Release);
    result.map_err(|e| Error::Invalid(format!("The update could not be installed: {e}")))
}

async fn download_and_install(app: &AppHandle, update: &Update) -> std::result::Result<(), String> {
    let (mut done, mut shown) = (0u64, u32::MAX);
    let report = |chunk: usize, total: Option<u64>| {
        done += chunk as u64;
        let percent = total.filter(|t| *t > 0).map_or(0, |t| (done * 100 / t).min(100) as u32);
        if percent != shown {
            shown = percent;
            let _ = app.emit("update-progress", percent);
        }
    };
    let bytes = update.download(report, || {}).await.map_err(|e| e.to_string())?;
    // The picture in the editor is kept, as when quitting.
    editor::close(app, true).map_err(|e| e.to_string())?;
    // The installer ends ScreenVault without the usual goodbye, and the new version takes the key again.
    let (update, app) = (update.clone(), app.clone());
    tauri::async_runtime::spawn_blocking(move || {
        update.verify(&bytes).map_err(|e| e.to_string())?;
        print_screen::give_back();
        let installed = update.install(&bytes).map_err(|e| e.to_string());
        if installed.is_err() && app.state::<Vault>().pipeline.settings().print_screen {
            print_screen::take();
        }
        installed
    })
    .await
    .map_err(|e| e.to_string())?
}
