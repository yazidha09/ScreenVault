//! Taking the Print Screen key over from the Windows snipping tool, and giving it back.
//!
//! Windows has a setting for whether that key opens its own tool. It is the user's, so what it was
//! before is written down first and restored when they switch this off, quit ScreenVault or uninstall it
//! (see `installer.nsh`, which reads the same place).

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::*;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Gdi::{GetObjectW, BITMAP, HGDIOBJ};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, GetClipboardData, GetClipboardOwner, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard,
};
/// The clipboard format of a picture (`CF_BITMAP`), which Windows offers for every picture there.
const CF_BITMAP: u32 = 2;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT, VK_SNAPSHOT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowThreadProcessId,
    HWND_MESSAGE, MSG, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SHUTTINGDOWN, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLIPBOARDUPDATE,
};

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

/// Windows is shutting down, restarting or signing the user out.
pub fn session_ending() -> bool {
    // SAFETY: a plain query.
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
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

// ---------------------------------------------------------------- over administrator windows

/// The clipboard as ScreenVault itself last filled it, so that its own copies are not taken for the key.
static OURS: AtomicU32 = AtomicU32::new(0);

/// To be called right after ScreenVault has put something on the clipboard.
pub fn copied_by_us() {
    // SAFETY: takes no arguments and cannot fail.
    OURS.store(unsafe { GetClipboardSequenceNumber() }, Relaxed);
}

/// While a window that runs as administrator is in front, Windows does not hand Print Screen to ScreenVault,
/// which runs without (its other shortcuts do arrive). It copies the whole screen to the clipboard instead,
/// as the key did before screenshot tools. That copy is the sign the key was pressed: a picture exactly the
/// size of the screen, put there by no program. `pressed` runs when one appears while `wanted` is true.
///
/// Nothing else is looked at: only while such a window is in front, and only whether the clipboard holds a
/// picture and how large it is, never what it shows.
pub fn answer_over_admin_windows(wanted: impl Fn() -> bool + Send + 'static, pressed: impl Fn() + Send + 'static) {
    let started = std::thread::Builder::new().name("sv-prtsc".into()).spawn(move || {
        // SAFETY: a message-only window of this thread, and plain queries about the clipboard and windows.
        unsafe {
            let Ok(window) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            ) else {
                return;
            };
            if AddClipboardFormatListener(window).is_err() {
                return;
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_CLIPBOARDUPDATE && wanted() && refused_key() {
                    pressed();
                }
                DispatchMessageW(&msg);
            }
        }
    });
    if let Err(e) = started {
        eprintln!("Print Screen over administrator windows: {e}");
    }
}

/// SAFETY: plain queries; the clipboard is closed again before returning.
unsafe fn refused_key() -> bool {
    if GetClipboardSequenceNumber() == OURS.load(Relaxed) || !admin_in_front() || GetClipboardOwner().is_ok() {
        return false;
    }
    if IsClipboardFormatAvailable(CF_BITMAP).is_err() {
        return false;
    }
    // Whoever put it there may still have the clipboard open for a moment.
    let opened = (0..10).any(|_| OpenClipboard(None).is_ok() || { std::thread::sleep(std::time::Duration::from_millis(20)); false });
    if !opened {
        return false;
    }
    let mut size = BITMAP::default();
    let read = GetClipboardData(CF_BITMAP)
        .map(|h| GetObjectW(HGDIOBJ(h.0), size_of::<BITMAP>() as i32, Some((&raw mut size).cast())) > 0)
        .unwrap_or(false);
    let _ = CloseClipboard();
    read && size.bmWidth == GetSystemMetrics(SM_CXVIRTUALSCREEN) && size.bmHeight.abs() == GetSystemMetrics(SM_CYVIRTUALSCREEN)
}

/// The window in front belongs to a program that runs as administrator, and ScreenVault does not.
unsafe fn admin_in_front() -> bool {
    let mut pid = 0;
    GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let Ok(front) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return true; // only programs above ours refuse even this
    };
    let theirs = elevated(front).unwrap_or(true);
    let _ = CloseHandle(front);
    theirs && !elevated(GetCurrentProcess()).unwrap_or(false)
}

unsafe fn elevated(process: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
    let mut answer = TOKEN_ELEVATION::default();
    let mut length = 0;
    let asked = GetTokenInformation(token, TokenElevation, Some((&raw mut answer).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut length);
    let _ = CloseHandle(token);
    asked.ok().map(|()| answer.TokenIsElevated != 0)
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
