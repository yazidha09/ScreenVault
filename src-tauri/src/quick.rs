//! Quick Find: a small search window that opens over any program.

use crate::window;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewWindowBuilder, Wry};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

pub const LABEL: &str = "quick";

/// Opens Quick Find, or closes it if it is already open.
pub fn toggle(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        if w.is_visible().unwrap_or(false) {
            return hide(app);
        }
    }
    let app = app.clone();
    std::thread::spawn(move || match window::get(&app, LABEL) {
        Ok(w) => {
            let _ = w.center();
            let _ = w.show();
            let _ = w.set_focus();
            let _ = w.emit("quick-shown", ());
        }
        Err(e) => eprintln!("Quick Find could not be opened: {e}"),
    });
}

pub fn describe(builder: WebviewWindowBuilder<'_, Wry, AppHandle>) -> WebviewWindowBuilder<'_, Wry, AppHandle> {
    builder
        .title(screenvault_core::i18n::tr("Quick Find"))
        .inner_size(680.0, 500.0)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
}

/// Closes Quick Find if the user has turned to another window. The web view passes the focus around
/// while it starts, which looks the same at first, so the decision is made a moment later.
pub fn focus_lost(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        let Some(w) = app.get_webview_window(LABEL) else { return };
        // SAFETY: plain query.
        let in_front = w.hwnd().is_ok_and(|h| h.0 == unsafe { GetForegroundWindow() }.0);
        if !in_front && w.is_visible().unwrap_or(false) {
            hide(&app);
        }
    });
}

pub fn hide(app: &AppHandle) {
    window::close(app, LABEL);
}
