//! The paste picker: the latest screenshots next to the pointer, over any program. Choosing one copies
//! it and pastes it into the program that was in front, as Ctrl+V would there.

use crate::window;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow, WebviewWindowBuilder, Wry};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, IsWindow, SetForegroundWindow};

pub const LABEL: &str = "paste";

/// The window that was in front when the picker opened, as a number because handles are not `Send`.
static TARGET: AtomicIsize = AtomicIsize::new(0);

/// Opens the picker next to the pointer, or closes it if it is open.
pub fn toggle(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        if w.is_visible().unwrap_or(false) {
            return hide(app);
        }
    }
    // SAFETY: plain query.
    let front = unsafe { GetForegroundWindow() };
    TARGET.store(front.0 as isize, Ordering::Release);
    let app = app.clone();
    std::thread::spawn(move || match window::get(&app, LABEL) {
        Ok(w) => {
            if let Some((x, y)) = beside_pointer(&w) {
                let _ = w.set_position(PhysicalPosition::new(x, y));
            }
            let _ = w.show();
            let _ = w.set_focus();
            let _ = w.emit("paste-shown", ());
        }
        Err(e) => eprintln!("The paste picker could not be opened: {e}"),
    });
}

pub fn describe(builder: WebviewWindowBuilder<'_, Wry, AppHandle>) -> WebviewWindowBuilder<'_, Wry, AppHandle> {
    builder
        .title(screenvault_core::i18n::tr("Paste a screenshot"))
        .inner_size(600.0, 318.0)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
}

/// Just below and right of the pointer, moved as far as needed to be wholly on its screen.
fn beside_pointer(w: &WebviewWindow) -> Option<(i32, i32)> {
    let size = w.outer_size().ok()?;
    let (width, height) = (size.width as i32, size.height as i32);
    let mut p = POINT::default();
    // SAFETY: plain queries with valid outputs.
    let work = unsafe {
        GetCursorPos(&mut p).ok()?;
        let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(monitor, &mut info).ok().ok()?;
        info.rcWork
    };
    let gap = 12;
    let x = (p.x + gap).min(work.right - width - gap).max(work.left + gap);
    let y = (p.y + gap).min(work.bottom - height - gap).max(work.top + gap);
    Some((x, y))
}

/// Closes the picker if the user has turned to another window, a moment later, as Quick Find does.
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

/// Brings back the program that was in front and presses Ctrl+V there. What is copied stays on the
/// clipboard, so it can still be pasted by hand where this does not reach, such as programs running
/// as administrator.
pub fn paste_into_previous() {
    let target = HWND(TARGET.load(Ordering::Acquire) as *mut _);
    // SAFETY: plain calls; a window that has gone away is simply not brought back.
    unsafe {
        if !target.is_invalid() && IsWindow(Some(target)).as_bool() {
            let _ = SetForegroundWindow(target);
        }
    }
    // Programs take a moment to be ready for keys after coming to the front.
    std::thread::sleep(Duration::from_millis(150));
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() },
        },
    };
    let keys = [key(VK_CONTROL, false), key(VK_V, false), key(VK_V, true), key(VK_CONTROL, true)];
    // SAFETY: the inputs are filled in as Windows requires.
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
}
