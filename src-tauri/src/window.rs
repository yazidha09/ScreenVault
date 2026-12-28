//! The windows drawn by the web view: created when needed, given up when they are not.
//!
//! The browser engine behind them takes ten times the memory of everything else in ScreenVault, and
//! most of the time it takes to start. Capturing, the tray and the shortcuts do without it. So none of
//! these windows exists until it is opened, and each disappears a while after it was closed.

use crate::{editor, paste, quick, Vault};
use screenvault_core::settings::Theme;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const MAIN: &str = "main";
/// A window that was closed opens instantly again for this long.
const KEEP: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Windows {
    /// When each hidden window was closed. Windows that are hidden for another reason, such as a
    /// capture, are not in here.
    closed: Mutex<HashMap<String, Instant>>,
    /// Held while a window is created, so that two requests do not create it twice.
    creating: Mutex<()>,
    /// Screenshot that the main window is to show. It asks for it, as it may not exist yet.
    opening: Mutex<Option<i64>>,
    /// Commands still running for a window.
    jobs: AtomicUsize,
}

/// Counts as a running command until dropped.
pub struct Job<'a>(&'a Windows);

impl Drop for Job<'_> {
    fn drop(&mut self) {
        self.0.jobs.fetch_sub(1, Relaxed);
    }
}

impl Windows {
    pub fn job(&self) -> Job<'_> {
        self.jobs.fetch_add(1, Relaxed);
        Job(self)
    }

    pub fn take_opening(&self) -> Option<i64> {
        self.opening.lock().unwrap().take()
    }
}

/// Returns the window, creating it hidden if necessary. Must not be called on the main thread:
/// creating a window there would deadlock on Windows.
pub fn get(app: &AppHandle, label: &str) -> tauri::Result<WebviewWindow> {
    let vault = app.state::<Vault>();
    let _one_at_a_time = vault.windows.creating.lock().unwrap();
    vault.windows.closed.lock().unwrap().remove(label);
    if let Some(w) = app.get_webview_window(label) {
        return Ok(w);
    }
    let config = app.config().app.windows.first().expect("the main window is configured");
    let builder = match label {
        quick::LABEL => quick::describe(WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html#quick".into()))),
        paste::LABEL => paste::describe(WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html#paste".into()))),
        editor::LABEL => editor::describe(WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html#editor".into()))),
        _ => WebviewWindowBuilder::from_config(app, config)?,
    };
    // What is seen until the page is there, so that nothing flashes.
    let (theme, color) = look(vault.pipeline.settings().theme);
    let mut builder = builder.visible(false).theme(theme).background_color(color);
    // Windows that share a profile must be started with identical browser arguments.
    if let Some(args) = config.additional_browser_args.as_deref() {
        builder = builder.additional_browser_args(args);
    }
    // And the same profile: the portable copy keeps it next to itself instead of in AppData.
    if let Some(dir) = crate::portable::program_data() {
        builder = builder.data_directory(dir.join("WebView"));
    }
    builder.build()
}

/// The color behind the panels of each theme, as the interface draws it (`--canvas`).
pub fn look(theme: Theme) -> (Option<tauri::Theme>, Color) {
    match theme {
        Theme::Dark => (Some(tauri::Theme::Dark), Color(0x0c, 0x0d, 0x10, 255)),
        Theme::Midnight => (Some(tauri::Theme::Dark), Color(0, 0, 0, 255)),
        Theme::Light => (Some(tauri::Theme::Light), Color(0xe9, 0xeb, 0xef, 255)),
        Theme::Paper => (Some(tauri::Theme::Light), Color(0xe8, 0xe1, 0xd0, 255)),
        Theme::System => (None, Color(0x0c, 0x0d, 0x10, 255)),
        Theme::Ocean => (Some(tauri::Theme::Dark), Color(0x07, 0x11, 0x1f, 255)),
        Theme::Forest => (Some(tauri::Theme::Dark), Color(0x0a, 0x12, 0x0e, 255)),
        Theme::Sunset => (Some(tauri::Theme::Dark), Color(0x16, 0x0e, 0x1c, 255)),
        Theme::Grape => (Some(tauri::Theme::Dark), Color(0x12, 0x0e, 0x1d, 255)),
        Theme::Arctic => (Some(tauri::Theme::Dark), Color(0x1b, 0x20, 0x29, 255)),
        Theme::Rose => (Some(tauri::Theme::Light), Color(0xf3, 0xe6, 0xea, 255)),
        Theme::Sand => (Some(tauri::Theme::Light), Color(0xec, 0xe4, 0xd6, 255)),
        Theme::Contrast => (Some(tauri::Theme::Dark), Color(0, 0, 0, 255)),
        Theme::Silver => (Some(tauri::Theme::Light), Color(0xe3, 0xe3, 0xe8, 255)),
        Theme::Graphite => (Some(tauri::Theme::Dark), Color(0x16, 0x16, 0x18, 255)),
    }
}

/// Gives the title bar the color behind the panels, so that the window looks like one piece.
/// Windows 10 has no such setting and keeps its usual title bar.
pub fn paint_frame(window: &WebviewWindow, color: &str) {
    if color.len() != 7 || !color.starts_with('#') {
        return;
    }
    let hex = |i: usize| color.get(i..i + 2).and_then(|h| u32::from_str_radix(h, 16).ok());
    let (Some(r), Some(g), Some(b)) = (hex(1), hex(3), hex(5)) else { return };
    #[cfg(windows)]
    if let Ok(handle) = window.hwnd() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR};
        let value: u32 = r | g << 8 | b << 16; // COLORREF is 0x00bbggrr
        // SAFETY: the window belongs to this process and the attribute takes a COLORREF. Failing,
        // as on Windows 10, only leaves the usual title bar.
        let _ = unsafe { DwmSetWindowAttribute(HWND(handle.0), DWMWA_CAPTION_COLOR, (&raw const value).cast(), 4) };
    }
    #[cfg(not(windows))]
    let _ = (window, r, g, b);
}

/// Brings the main window to the front, from any thread.
pub fn show_main(app: &AppHandle) {
    let vault = app.state::<Vault>();
    vault.pipeline.begin();
    let show = |w: WebviewWindow| {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    };
    vault.windows.closed.lock().unwrap().remove(MAIN);
    if let Some(w) = app.get_webview_window(MAIN) {
        return show(w);
    }
    let app = app.clone();
    std::thread::spawn(move || match get(&app, MAIN) {
        Ok(w) => show(w),
        Err(e) => eprintln!("the window could not be opened: {e}"),
    });
}

/// Opens the main window on one screenshot.
pub fn show_item(app: &AppHandle, id: i64) {
    *app.state::<Vault>().windows.opening.lock().unwrap() = Some(id);
    show_main(app);
    let _ = app.emit_to(MAIN, "show-item", ());
}

/// Hides a window the user is done with, and gives it up unless it is opened again soon.
pub fn close(app: &AppHandle, label: &str) {
    let Some(window) = app.get_webview_window(label) else { return };
    let _ = window.hide();
    let closed = Instant::now();
    app.state::<Vault>().windows.closed.lock().unwrap().insert(label.to_owned(), closed);
    let (app, label) = (app.clone(), label.to_owned());
    std::thread::spawn(move || loop {
        std::thread::sleep(KEEP);
        let vault = app.state::<Vault>();
        let _not_while_creating = vault.windows.creating.lock().unwrap();
        // Opened since, and perhaps closed again: then a newer thread looks after it.
        if vault.windows.closed.lock().unwrap().get(&label) != Some(&closed) {
            return;
        }
        // A backup, for example. Its window has to be there to report the result.
        if vault.windows.jobs.load(Relaxed) > 0 || label == editor::LABEL && vault.draft.lock().unwrap().is_some() {
            continue;
        }
        vault.windows.closed.lock().unwrap().remove(&label);
        if let Some(w) = app.get_webview_window(&label) {
            let _ = w.destroy();
        }
        if app.webview_windows().keys().all(|l| *l == label) {
            vault.rest();
        }
        return;
    });
}
