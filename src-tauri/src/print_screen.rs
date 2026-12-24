//! Taking the Print Screen key over from the Windows snipping tool, and giving it back.
//!
//! Windows has a setting for whether that key opens its own tool. It is the user's, so what it was
//! before is written down first and restored when they switch this off, quit ScreenVault or uninstall it
//! (see `installer.nsh`, which reads the same place).

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_SNAPSHOT};

/// Name of the key as a shortcut.
pub const KEY: &str = "PrintScreen";

/// A number below `HKEY_CURRENT_USER`.
struct Entry {
    folder: PCWSTR,
    name: PCWSTR,
}

const WINDOWS: Entry = Entry { folder: w!("Control Panel\\Keyboard"), name: w!("PrintScreenKeyForSnippingEnabled") };
const BEFORE: Entry = Entry { folder: w!("Software\\ScreenVault"), name: w!("PrintScreenBefore") };
/// Stands for "was not set at all".
const ABSENT: u32 = 2;

fn check(result: WIN32_ERROR) -> windows::core::Result<()> {
    if result == ERROR_SUCCESS { Ok(()) } else { Err(result.into()) }
}

impl Entry {
    fn get(&self) -> Option<u32> {
        let (mut value, mut size) = (0u32, 4u32);
        // SAFETY: the output has the size of the only type that is accepted.
        let result = unsafe {
            let out = Some((&raw mut value).cast());
            RegGetValueW(HKEY_CURRENT_USER, self.folder, self.name, RRF_RT_REG_DWORD, None, out, Some(&mut size))
        };
        (result == ERROR_SUCCESS).then_some(value)
    }

    fn set(&self, value: u32) -> windows::core::Result<()> {
        // SAFETY: the data is a DWORD, as the type says.
        check(unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, self.folder, self.name, REG_DWORD.0, Some((&raw const value).cast()), 4)
        })
    }

    fn remove(&self) -> windows::core::Result<()> {
        // SAFETY: names one value, nothing else is touched.
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, self.folder, self.name) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            other => check(other),
        }
    }
}

/// Stops the Windows tool from reacting to the key.
pub fn take() {
    report(take_from(&WINDOWS, &BEFORE));
}

/// Puts the setting back to what it was. Does nothing if it was never taken.
pub fn give_back() {
    report(give_back_to(&WINDOWS, &BEFORE));
}

/// Whether some program really holds the key. For a moment after the setting has changed, Windows
/// reports success for a registration but never delivers the key, so success alone proves nothing.
pub fn is_held() -> bool {
    const PROBE: i32 = 0x5c01;
    // SAFETY: registers the key for this thread, which only works if nobody has it, and lets go again.
    unsafe {
        let free = RegisterHotKey(None, PROBE, MOD_NOREPEAT, VK_SNAPSHOT.0 as u32).is_ok();
        if free {
            let _ = UnregisterHotKey(None, PROBE);
        }
        !free
    }
}

fn report(result: windows::core::Result<()>) {
    if let Err(e) = result {
        eprintln!("Print Screen setting: {}", e.message());
    }
}

fn take_from(setting: &Entry, before: &Entry) -> windows::core::Result<()> {
    // Already written down after an unexpected end: the setting itself is ours then.
    if before.get().is_none() {
        before.set(setting.get().unwrap_or(ABSENT))?;
    }
    // Writing it again would make Windows hesitate over the key for a moment, for nothing.
    if setting.get() == Some(0) {
        return Ok(());
    }
    setting.set(0)
}

fn give_back_to(setting: &Entry, before: &Entry) -> windows::core::Result<()> {
    match before.get() {
        None => return Ok(()),
        Some(ABSENT) => setting.remove()?,
        Some(value) => setting.set(value)?,
    }
    before.remove()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_users_setting_comes_back_as_it_was() {
        let folder = w!("Software\\ScreenVault-tests");
        let (setting, before) = (Entry { folder, name: w!("Setting") }, Entry { folder, name: w!("Before") });
        for original in [None, Some(0), Some(1)] {
            match original {
                Some(v) => setting.set(v).unwrap(),
                None => setting.remove().unwrap(),
            }
            give_back_to(&setting, &before).unwrap();
            assert_eq!(setting.get(), original, "nothing was taken");
            take_from(&setting, &before).unwrap();
            take_from(&setting, &before).unwrap(); // as after a crash
            assert_eq!(setting.get(), Some(0));
            give_back_to(&setting, &before).unwrap();
            assert_eq!((setting.get(), before.get()), (original, None));
        }
        // SAFETY: removes the key this test has created.
        let _ = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, folder) };
    }
}
