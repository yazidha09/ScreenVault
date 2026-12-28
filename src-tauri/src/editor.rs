//! The window for drawing on a picture and blurring parts of it.
//!
//! It opens right after a capture, before anything is saved: what the user blurs is then never
//! written to the library. Pictures that are in the library already are not changed; the result is
//! saved next to them.

use crate::snip::Shot;
use crate::{capture, window, Vault};
use screenvault_core::pipeline::CapturedFrom;
use screenvault_core::{imaging, library, ocr, private, Error, Result};
use serde::Serialize;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow, WebviewWindowBuilder, Wry};

pub const LABEL: &str = "editor";
/// Room around the picture for the tools.
const TOOLS: (f64, f64) = (48.0, 150.0);
const SMALLEST: (f64, f64) = (900.0, 560.0);

/// What is being drawn on.
pub struct Draft {
    number: u32,
    shot: Shot,
    from: Option<CapturedFrom>,
    /// The screenshot in the library, unless it has just been captured.
    original: Option<(i64, String)>,
}

#[derive(Serialize)]
pub struct DraftInfo {
    /// Part of the picture's address, so that it is never mistaken for an earlier one.
    number: u32,
    width: u32,
    height: u32,
    /// Not saved anywhere yet.
    fresh: bool,
    name: String,
}

impl Draft {
    fn new(shot: Shot, from: Option<CapturedFrom>, original: Option<(i64, String)>) -> Self {
        static NUMBER: AtomicU32 = AtomicU32::new(1);
        Self { number: NUMBER.fetch_add(1, Ordering::Relaxed), shot, from, original }
    }

    pub fn fresh(shot: Shot, from: Option<CapturedFrom>) -> Self {
        Self::new(shot, from, None)
    }

    pub fn of(vault: &Vault, id: i64) -> Result<Self> {
        let (path, format) = library::locate(&vault.db, id)?;
        if format == "mp4" {
            return Err(Error::Invalid("Videos cannot be drawn on.".into()));
        }
        if format == "pdf" {
            return Err(Error::Invalid("PDFs cannot be drawn on.".into()));
        }
        let name = library::detail(&vault.db, id)?.item.filename;
        let img = imaging::decode(&path)?.into_rgba8();
        let shot = Shot { width: img.width(), height: img.height(), rgba: img.into_raw() };
        Ok(Self::new(shot, None, Some((id, name))))
    }
}

/// Opens the editor. If it is still busy with another fresh capture, this one is saved as it is.
pub fn open(app: &AppHandle, draft: Draft) -> Result<()> {
    let vault = app.state::<Vault>();
    let mut slot = vault.draft.lock().unwrap();
    if slot.is_some() {
        drop(slot);
        let window = app.get_webview_window(LABEL);
        if draft.original.is_some() {
            window.inspect(|w| drop(w.set_focus()));
            return Err(Error::Invalid("Finish the picture that is open in the editor first.".into()));
        }
        let note = "The editor is still open with another one.";
        return capture::save(app, draft.shot, draft.from, "Capture", Some(note), false);
    }
    let size = (draft.shot.width, draft.shot.height);
    *slot = Some(draft);
    drop(slot);
    let Some(window) = prepare(app) else {
        close(app, true)?;
        return Err(Error::Invalid("The editor could not be opened. The screenshot was saved.".into()));
    };
    place(app, &window, size);
    let _ = window.emit_to(LABEL, "editor-open", ());
    // It shows itself once the picture is loaded. If anything goes wrong there, show it anyway: the
    // user must be able to see and close it.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(4));
        if window.app_handle().state::<Vault>().draft.lock().unwrap().is_some() && !window.is_visible().unwrap_or(true) {
            let _ = window.show();
        }
    });
    Ok(())
}

/// Creates the window, hidden, unless it exists. Not on the main thread, see `window::get`.
pub fn prepare(app: &AppHandle) -> Option<WebviewWindow> {
    window::get(app, LABEL).inspect_err(|e| eprintln!("the editor could not be opened: {e}")).ok()
}

pub fn describe(builder: WebviewWindowBuilder<'_, Wry, AppHandle>) -> WebviewWindowBuilder<'_, Wry, AppHandle> {
    builder
        .title(screenvault_core::i18n::tr("Draw on screenshot"))
        .inner_size(SMALLEST.0, SMALLEST.1)
        .min_inner_size(SMALLEST.0, SMALLEST.1)
}

/// As large as the picture needs, within the screen the pointer is on.
fn place(app: &AppHandle, window: &WebviewWindow, (w, h): (u32, u32)) {
    let pointer = app.cursor_position().unwrap_or_default();
    let monitor = app.monitor_from_point(pointer.x, pointer.y).ok().flatten().or(app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let (scale, area) = (monitor.scale_factor(), monitor.work_area());
    let room = (area.size.width as f64 / scale * 0.94, area.size.height as f64 / scale * 0.92);
    let width = (w as f64 / scale + TOOLS.0).clamp(SMALLEST.0.min(room.0), room.0);
    let height = (h as f64 / scale + TOOLS.1).clamp(SMALLEST.1.min(room.1), room.1);
    let x = area.position.x as f64 + (area.size.width as f64 - width * scale) / 2.0;
    let y = area.position.y as f64 + (area.size.height as f64 - height * scale) / 2.0;
    let _ = window.unminimize();
    // Moved first: the size depends on the scale of the screen it is on.
    let _ = window.set_position(tauri::PhysicalPosition::new(x as i32, y as i32));
    let _ = window.set_size(tauri::LogicalSize::new(width, height));
}

pub fn info(vault: &Vault) -> Option<DraftInfo> {
    vault.draft.lock().unwrap().as_ref().map(|d| DraftInfo {
        number: d.number,
        width: d.shot.width,
        height: d.shot.height,
        fresh: d.original.is_none(),
        name: d.original.as_ref().map(|o| o.1.clone()).unwrap_or_default(),
    })
}

/// Where the picture shows e-mail addresses, phone numbers, card numbers and the like.
pub fn private_spots(vault: &Vault) -> Result<Vec<private::Spot>> {
    // A copy, so that the editor is not held up while the text is read.
    let shot = vault.draft.lock().unwrap().as_ref().map(|d| (d.shot.rgba.clone(), d.shot.width, d.shot.height));
    let Some((rgba, width, height)) = shot else { return Err(Error::Invalid("There is no picture open.".into())) };
    let image = imaging::from_rgba(rgba, width, height)?;
    let lines = ocr::open(&vault.pipeline.settings().ocr_language)?.words(&image)?;
    Ok(private::find(&lines))
}

/// The picture as a BMP file: it only moves within this computer, so packing it would waste time.
pub fn bitmap(vault: &Vault, number: i64) -> Option<Vec<u8>> {
    let draft = vault.draft.lock().unwrap();
    let shot = &draft.as_ref().filter(|d| d.number as i64 == number)?.shot;
    let mut out = Vec::with_capacity(54 + shot.rgba.len());
    out.extend(b"BM");
    out.extend((54 + shot.rgba.len() as u32).to_le_bytes());
    out.extend([0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0]);
    out.extend((shot.width as i32).to_le_bytes());
    out.extend((-(shot.height as i32)).to_le_bytes()); // top row first
    out.extend([1, 0, 32, 0]);
    out.extend([0; 24]);
    for p in shot.rgba.as_chunks::<4>().0 {
        out.extend([p[2], p[1], p[0], 255]);
    }
    Some(out)
}

/// Saves what the user has made of the draft, and closes the editor.
pub fn save(app: &AppHandle, shot: Shot) -> Result<()> {
    let vault = app.state::<Vault>();
    let draft = vault.draft.lock().unwrap().take();
    let Some(draft) = draft else { return Err(Error::Invalid("There is nothing to save.".into())) };
    hide(app);
    match &draft.original {
        None => capture::save(app, shot, draft.from, "Capture", None, false),
        Some((id, _)) => match vault.pipeline.add_edited(shot.rgba, shot.width, shot.height, *id) {
            Ok(new) => {
                let _ = app.emit("captured", new);
                Ok(())
            }
            Err(e) => {
                // Nothing is lost: the editor comes back with everything in it.
                *vault.draft.lock().unwrap() = Some(draft);
                ready(app);
                Err(e)
            }
        },
    }
}

/// Closes the editor without its drawings. `keep`: a fresh capture is saved as it was captured.
pub fn close(app: &AppHandle, keep: bool) -> Result<()> {
    let draft = app.state::<Vault>().draft.lock().unwrap().take();
    hide(app);
    match draft {
        Some(d) if keep && d.original.is_none() => capture::save(app, d.shot, d.from, "Capture", None, false),
        _ => Ok(()),
    }
}

/// The picture is loaded: show the window.
pub fn ready(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn hide(app: &AppHandle) {
    window::close(app, LABEL);
}
