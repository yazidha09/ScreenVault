//! Capture through Windows' own snipping overlay, for those who prefer it.
//!
//! `ms-screenclip:` opens the same overlay as Win+Shift+S; the result arrives on the clipboard. The
//! clipboard is only looked at while a capture that ScreenVault started is in progress.

use crate::capture::read_clipboard_image;
use crate::snip::Shot;
use screenvault_core::{Error, Result};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(120);
const TIME_LIMIT: Duration = Duration::from_secs(180);
/// How long the overlay may take to appear.
const APPEAR_LIMIT: Duration = Duration::from_secs(15);
/// Gap between the overlay closing and the image arriving; after that it was cancelled.
const DELIVERY_LIMIT: Duration = Duration::from_secs(3);

/// Blocks until the user has picked an area; `None` if they cancelled.
pub fn pick() -> Result<Option<Shot>> {
    let mut sequence = platform::clipboard_sequence();
    platform::open_overlay()?;
    let started = Instant::now();
    let mut overlay_seen: Option<Instant> = None;
    while started.elapsed() < TIME_LIMIT {
        std::thread::sleep(POLL);
        let now = platform::clipboard_sequence();
        if now != sequence {
            match read_clipboard_image() {
                Ok(image) => return Ok(Some(image)),
                Err(arboard::Error::ClipboardOccupied) => {} // try again shortly
                Err(_) => sequence = now,                    // something else was copied
            }
        }
        if platform::overlay_is_active() {
            overlay_seen = Some(Instant::now());
        }
        let cancelled = match overlay_seen {
            Some(t) => t.elapsed() > DELIVERY_LIMIT,
            None => started.elapsed() > APPEAR_LIMIT,
        };
        if cancelled {
            return Ok(None);
        }
    }
    Ok(None)
}

#[cfg(windows)]
mod platform {
    use super::*;
    use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    pub fn clipboard_sequence() -> u32 {
        // SAFETY: takes no arguments and cannot fail.
        unsafe { GetClipboardSequenceNumber() }
    }

    pub fn open_overlay() -> Result<()> {
        tauri_plugin_opener::open_url("ms-screenclip:", None::<&str>)
            .map_err(|e| Error::Invalid(format!("The Windows snipping tool could not be opened: {e}")))
    }

    pub fn overlay_is_active() -> bool {
        let name = foreground_program().to_lowercase();
        ["snippingtool.exe", "screenclippinghost.exe", "screensketch.exe"].iter().any(|n| name.ends_with(n))
    }

    fn foreground_program() -> String {
        // SAFETY: takes no arguments; a missing window is handled by the lookup.
        let path = crate::program::path_of(unsafe { GetForegroundWindow() });
        path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;
    pub fn clipboard_sequence() -> u32 {
        0
    }
    pub fn open_overlay() -> Result<()> {
        Err(Error::Invalid("Capture is not available on this platform yet.".into()))
    }
    pub fn overlay_is_active() -> bool {
        false
    }
}
