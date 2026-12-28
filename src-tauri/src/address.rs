//! The web address a browser window shows, so that a screenshot of it can lead back there.
//!
//! Read once, when a window of a known browser is captured, from its address bar, the way screen readers
//! read it (UI Automation). Kept with the screenshot on this computer, never sent anywhere. Off with
//! `Settings::remember_pages`.

use std::sync::mpsc::channel;
use std::time::Duration;
use windows::Win32::Foundation::HWND;

/// Browsers whose address bar is the first text field of their window, ahead of the page.
const BROWSERS: &[&str] = &[
    "chrome", "msedge", "brave", "firefox", "opera", "opera_gx", "vivaldi", "arc", "zen", "librewolf", "floorp", "waterfox",
    "chromium", "thorium", "yandex", "whale", "browser",
];
/// A browser that does not answer in time is not waited for: the screenshot matters more.
const PATIENCE: Duration = Duration::from_millis(1500);

/// The address `window` shows, if it is a browser's.
pub fn of(window: isize) -> Option<String> {
    let exe = crate::program::path_of(HWND(window as *mut _))?;
    let name = exe.file_stem()?.to_string_lossy().to_lowercase();
    if !BROWSERS.contains(&name.as_str()) {
        return None;
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        // SAFETY: COM objects created and used on this thread only.
        let _ = tx.send(unsafe { read(window) }.ok().flatten());
    });
    let raw = rx.recv_timeout(PATIENCE).ok().flatten()?;
    page(&raw)
}

/// What an address bar holds, as an address to open: browsers leave out "https://", and a bar being typed in
/// holds words instead.
fn page(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.contains(char::is_whitespace) {
        return None;
    }
    screenvault_core::facts::web_link(raw)
}

unsafe fn read(window: isize) -> windows::core::Result<Option<String>> {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::{VARIANT, VT_I4};
    use windows::Win32::UI::Accessibility::*;
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let ui: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
    let root = ui.ElementFromHandle(HWND(window as *mut _))?;
    let mut edit = VARIANT::default();
    (*edit.Anonymous.Anonymous).vt = VT_I4;
    (*edit.Anonymous.Anonymous).Anonymous.lVal = UIA_EditControlTypeId.0;
    let condition = ui.CreatePropertyCondition(UIA_ControlTypePropertyId, &edit)?;
    // The first one is the address bar: it comes before the page, so the page is not looked through.
    let bar = root.FindFirst(TreeScope_Descendants, &condition)?;
    let value: IUIAutomationValuePattern = bar.GetCurrentPatternAs(UIA_ValuePatternId)?;
    Ok(Some(value.CurrentValue()?.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_bars_become_addresses() {
        assert_eq!(page("github.com/yazidha09/ScreenVault").as_deref(), Some("https://github.com/yazidha09/ScreenVault"));
        assert_eq!(page("https://www.youtube.com/watch?v=abc").as_deref(), Some("https://www.youtube.com/watch?v=abc"));
        assert_eq!(page("http://localhost:5173/").as_deref(), Some("http://localhost:5173/"));
        assert_eq!(page("how to screenshot"), None, "words being typed");
        assert_eq!(page(""), None);
        assert_eq!(page("chrome://settings"), None, "browser pages cannot be opened from outside");
    }

    /// Reads the open browser windows of this computer; prints only the sites. `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn reads_open_browsers() {
        use windows::core::BOOL;
        use windows::Win32::Foundation::LPARAM;
        use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};
        unsafe extern "system" fn each(w: HWND, found: LPARAM) -> BOOL {
            if unsafe { IsWindowVisible(w) }.as_bool() {
                if let Some(url) = of(w.0 as isize) {
                    let site = url.split('/').nth(2).unwrap_or("?").to_owned();
                    unsafe { (*(found.0 as *mut Vec<String>)).push(site) };
                }
            }
            true.into()
        }
        let mut found: Vec<String> = Vec::new();
        let started = std::time::Instant::now();
        unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) }.unwrap();
        println!("sites: {found:?} in {:?}", started.elapsed());
        assert!(!found.is_empty(), "no browser window open");
    }
}
