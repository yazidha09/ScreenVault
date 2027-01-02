//! Capturing: hide our window, let the user pick, then do what they chose and confirm it.

use crate::snip::{self, Card, Hud, HudButton, Mode, Picked, Pin, Rect, Shot, Source, LARGEST_PICTURE};
use crate::{editor, record, scroll, show_window, windows_tool, Vault};
use screenvault_core::pipeline::{CaptureTag, CapturedFrom};
use screenvault_core::settings::{AfterCapture, CaptureTool, Settings, TagCaptures};
use screenvault_core::{animation, imaging, library, ocr, Error, Result};
use std::sync::atomic::Ordering;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

/// Whoever presses the key twice to end a recording does not want a screenshot.
const AFTER_SESSION: Duration = Duration::from_millis(1_200);

/// Starts a capture in the background. `from_window` hides our window so it is not in the way.
pub fn start(app: &AppHandle, mode: Mode, from_window: bool) {
    start_after(app, mode, from_window, false);
}

/// As `start`, after the timer: time to open a menu, which the capture screen then shows as it is.
pub fn start_after(app: &AppHandle, mode: Mode, from_window: bool, timer: bool) {
    // While something is being recorded, every one of these shortcuts ends it. Opening the capture screen
    // instead would cover everything with a still picture, as if the computer had frozen, while the
    // recording goes on behind it.
    let just_ended = app.state::<Vault>().session_ended.lock().unwrap().is_some_and(|t| t.elapsed() < AFTER_SESSION);
    if finish_session(app) || just_ended && !from_window {
        return;
    }
    if app.state::<Vault>().capturing.swap(true, Ordering::AcqRel) {
        // The same key again while the capture screen is open: the whole screen, at once.
        if matches!(mode, Mode::Image | Mode::Edit) {
            if let Some(snipper) = &app.state::<Vault>().snipper {
                snipper.take_screen();
            }
        }
        return;
    }
    let busy = Busy(app.clone());
    app.state::<Vault>().pipeline.begin(); // whoever captures wants to find it, too
    let app = app.clone();
    std::thread::spawn(move || {
        if mode == Mode::Edit {
            editor::prepare(&app); // ready by the time something is selected
        }
        let window = app.get_webview_window("main").filter(|_| from_window);
        let (mut mode, mut wait) = (mode, timer);
        let picked = loop {
            if wait {
                if let Some(w) = &window {
                    hide_at_once(w);
                }
                if !countdown(&app) {
                    break Ok(Picked::Cancelled);
                }
            }
            match pick(&app, mode, window.as_ref()) {
                // D on the capture screen: it closes, and opens again after the timer.
                Ok(Picked::Timer(later)) => (mode, wait) = (later, true),
                other => break other,
            }
        };
        let vault = app.state::<Vault>();
        let _saving = Saving::start(&vault);
        let live = matches!(picked, Ok(Picked::Area { .. }));
        // The next capture may start while this one is still being saved, but not while it is recorded.
        let busy = live.then_some(busy);
        if window.is_some() && !live {
            show_window(&app);
        }
        let result = picked.and_then(|p| finish(&app, p, from_window, busy));
        if window.is_some() && live {
            show_window(&app); // not earlier: it would cover what is being recorded
        }
        if let Err(e) = result {
            if !from_window {
                card(&app, "Capture failed", &e.to_string(), None, None);
            }
            let _ = app.emit("capture-failed", e.to_string());
        }
    });
}

/// Saves the whole screen under the pointer at once: nothing appears before it is taken, and the
/// editor is not opened. Pressed while the capture screen is open, it takes the whole screen there.
pub fn screen(app: &AppHandle, from_window: bool) {
    let just_ended = app.state::<Vault>().session_ended.lock().unwrap().is_some_and(|t| t.elapsed() < AFTER_SESSION);
    if finish_session(app) || just_ended && !from_window {
        return;
    }
    if app.state::<Vault>().snipper.is_none() {
        card(app, "Capture failed", "ScreenVault's capture tool could not be started.", None, None);
        return;
    }
    if app.state::<Vault>().capturing.swap(true, Ordering::AcqRel) {
        if let Some(snipper) = &app.state::<Vault>().snipper {
            snipper.take_screen();
        }
        return;
    }
    let busy = Busy(app.clone());
    app.state::<Vault>().pipeline.begin();
    let app = app.clone();
    std::thread::spawn(move || {
        let window = app.get_webview_window("main").filter(|_| from_window);
        if let Some(w) = &window {
            hide_at_once(w);
        }
        let vault = app.state::<Vault>();
        let grabbed = vault.snipper.as_ref().and_then(|s| s.grab_screen());
        drop(busy);
        if window.is_some() {
            show_window(&app);
        }
        let result = match grabbed {
            Some((shot, source)) => {
                let _saving = Saving::start(&vault);
                let from = captured_from(&app, source);
                save(&app, shot, from, "Capture", None, from_window)
            }
            None => Err(Error::Invalid("The screen could not be captured.".into())),
        };
        if let Err(e) = result {
            if !from_window {
                card(&app, "Capture failed", &e.to_string(), None, None);
            }
            let _ = app.emit("capture-failed", e.to_string());
        }
    });
}

/// Nothing else can be captured until this is dropped, however that happens.
struct Busy(AppHandle);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.state::<Vault>().capturing.store(false, Ordering::Release);
    }
}

/// Quitting waits until this is dropped, so that nothing gets lost.
struct Saving<'a>(&'a Vault);

impl<'a> Saving<'a> {
    fn start(vault: &'a Vault) -> Self {
        vault.saving.fetch_add(1, Ordering::AcqRel);
        Self(vault)
    }
}

impl Drop for Saving<'_> {
    fn drop(&mut self) {
        self.0.saving.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Ends the recording or scrolling in progress, keeping it. False if there is none.
pub fn finish_session(app: &AppHandle) -> bool {
    let vault = app.state::<Vault>();
    let session = vault.session.lock().unwrap();
    let Some(clicks) = session.as_ref() else { return false };
    // Already over but still being tidied up: nothing to end, and nothing to start either.
    let _ = clicks.send(HudButton::Done);
    if let Some(s) = &vault.snipper {
        s.show_saving();
    }
    true
}

fn pick(app: &AppHandle, mode: Mode, window: Option<&WebviewWindow>) -> Result<Picked> {
    let vault = app.state::<Vault>();
    let settings = vault.pipeline.settings();
    let windows_could = matches!(mode, Mode::Image | Mode::Edit | Mode::Text | Mode::Table);
    let own = settings.capture_tool == CaptureTool::ScreenVault || !windows_could;
    if let (true, Some(snipper)) = (own, &vault.snipper) {
        if let Some(w) = window {
            hide_at_once(w);
        }
        return Ok(snipper.pick(mode, accent(&settings)));
    }
    if !windows_could {
        return Err(Error::Invalid("ScreenVault's capture tool could not be started.".into()));
    }
    if let Some(w) = window {
        let _ = w.minimize();
        std::thread::sleep(Duration::from_millis(250)); // let the minimise animation finish
    }
    Ok(windows_tool::pick()?.map_or(Picked::Cancelled, |shot| Picked::Image { shot, mode, from: None }))
}

/// Counts down the seconds chosen in Settings. False if the user pressed Esc.
fn countdown(app: &AppHandle) -> bool {
    let vault = app.state::<Vault>();
    let settings = vault.pipeline.settings();
    match &vault.snipper {
        Some(s) => s.countdown(settings.timer_seconds.clamp(1, 60), accent(&settings)),
        None => {
            std::thread::sleep(Duration::from_secs(settings.timer_seconds.clamp(1, 60) as u64));
            true
        }
    }
}

/// Starts drawing on the live screen, or ends it. `from_window` moves our window out of the way first.
pub fn ink(app: &AppHandle, from_window: bool) {
    let vault = app.state::<Vault>();
    let Some(snipper) = &vault.snipper else { return };
    if from_window {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.minimize();
        }
    }
    snipper.ink(accent(&vault.pipeline.settings()));
}

/// Starts a step guide: a screenshot at every click. The same shortcut, or Save guide, ends it.
pub fn steps(app: &AppHandle, from_window: bool) {
    let just_ended = app.state::<Vault>().session_ended.lock().unwrap().is_some_and(|t| t.elapsed() < AFTER_SESSION);
    if finish_session(app) || just_ended && !from_window {
        return;
    }
    if app.state::<Vault>().capturing.swap(true, Ordering::AcqRel) {
        return;
    }
    let busy = Busy(app.clone());
    app.state::<Vault>().pipeline.begin();
    let app = app.clone();
    std::thread::spawn(move || {
        // Out of the way, but still in the taskbar: the guide may be about ScreenVault itself.
        let window = app.get_webview_window("main").filter(|_| from_window);
        if let Some(w) = &window {
            let _ = w.minimize();
        }
        let made = make_guide(&app, busy, from_window);
        if window.is_some() {
            show_window(&app); // where the new guide is announced
        }
        if let Err(e) = made {
            card(&app, "Step guide failed", &e.to_string(), None, None);
        }
    });
}

fn make_guide(app: &AppHandle, busy: Busy, from_window: bool) -> Result<()> {
    let vault = app.state::<Vault>();
    let accent = accent(&vault.pipeline.settings());
    let screen = snip::screen_under_pointer();
    let text = crate::steps::progress(0);
    let buttons = vec![(HudButton::Done, "Save guide"), (HudButton::Undo, "Undo step"), (HudButton::Cancel, "Discard")];
    let hud = Hud { area: screen, text, buttons, accent: 0, border: false, microphone: false };
    let taken = session(app, hud, Some(busy), |buttons, snipper| {
        Ok(crate::steps::record(buttons, &|n| snipper.set_hud_text(crate::steps::progress(n))))
    })?;
    let Some(steps) = taken.filter(|s| !s.is_empty()) else { return Ok(()) };
    let _saving = Saving::start(&vault);
    let count = steps.len();
    let shot = crate::steps::compose(&steps, accent).map_err(|e| Error::Invalid(e.message()))?;
    drop(steps);
    let note = match count {
        crate::steps::MOST => "Step guides end after 30 steps.".to_owned(),
        1 => "Step guide, 1 step".to_owned(),
        n => format!("Step guide, {n} steps"),
    };
    if from_window {
        show_window(app); // it announces the guide itself
    }
    save(app, shot, None, "Step guide", Some(&note), from_window)
}

fn accent(settings: &Settings) -> u32 {
    u32::from_str_radix(settings.accent.trim_start_matches('#'), 16).unwrap_or(0x7c8cff)
}

/// Hides the window without its fade, and returns once it is off the screen.
fn hide_at_once(w: &WebviewWindow) {
    let Ok(handle) = w.hwnd() else { return };
    snip::set_animated(handle.0 as isize, false);
    let _ = w.hide();
    let _ = w.is_visible(); // answered by the window's thread, so after it has been hidden
    snip::wait_for_screen();
    snip::set_animated(handle.0 as isize, true);
}

fn finish(app: &AppHandle, picked: Picked, from_window: bool, busy: Option<Busy>) -> Result<()> {
    match picked {
        Picked::Cancelled | Picked::Timer(_) => Ok(()),
        Picked::Color(color) => {
            copy(|c| c.set_text(color.clone()))?;
            card(app, "Color copied", &color, None, None);
            Ok(())
        }
        Picked::Length(length) => {
            copy(|c| c.set_text(length.clone()))?;
            card(app, "Length copied", &length, None, None);
            Ok(())
        }
        Picked::Image { shot, mode: Mode::Text, .. } => copy_text_in(app, &shot, true).map(drop),
        Picked::Image { shot, mode: Mode::Table, .. } => {
            let copied = copy_table_of(app, &imaging::from_rgba(shot.rgba, shot.width, shot.height)?)?;
            card(app, "Table copied", &copied.describe(), None, None);
            Ok(())
        }
        Picked::Parts { parts, together } => save_parts(app, parts, together, from_window),
        Picked::Image { shot, mode, from } => {
            let from = captured_from(app, from);
            let draw = mode == Mode::Edit || app.state::<Vault>().pipeline.settings().edit_after_capture;
            match draw {
                true => editor::open(app, editor::Draft::fresh(shot, from)),
                false => save(app, shot, from, "Capture", None, from_window),
            }
        }
        Picked::Area { area, mode: Mode::Scroll, from, .. } => scroll_through(app, area, from, from_window, busy),
        Picked::Area { area, mode, from, window } => {
            record_area(app, area, mode == Mode::Gif, from, window, from_window, busy)
        }
    }
}

/// Space between the parts of one picture, and its colour.
const PART_GAP: u32 = 16;
const PART_BACKGROUND: [u8; 4] = [0xe9, 0xeb, 0xef, 255];

/// Parts marked together: one picture with each under the other, or a screenshot for each.
fn save_parts(app: &AppHandle, parts: Vec<(Shot, Option<Source>)>, together: bool, from_window: bool) -> Result<()> {
    let count = parts.len();
    if together {
        // Tagged like the window most of it came from: the first that has one.
        let from = captured_from(app, parts.iter().find_map(|p| p.1.clone()));
        let pieces: Vec<_> = parts.into_iter().map(|(s, _)| (s.rgba, s.width, s.height)).collect();
        let (rgba, width, height) = imaging::stack(&pieces, PART_GAP, PART_BACKGROUND);
        let shot = Shot { rgba, width, height };
        if app.state::<Vault>().pipeline.settings().edit_after_capture {
            return editor::open(app, editor::Draft::fresh(shot, from));
        }
        let note = format!("{count} parts in one picture");
        return save(app, shot, from, "Capture", Some(&note), from_window);
    }
    for (i, (shot, from)) in parts.into_iter().enumerate() {
        let note = (i + 1 == count).then(|| format!("{count} screenshots saved"));
        save(app, shot, captured_from(app, from), "Capture", note.as_deref(), from_window)?;
    }
    Ok(())
}

fn captured_from(app: &AppHandle, from: Option<Source>) -> Option<CapturedFrom> {
    let settings = app.state::<Vault>().pipeline.settings();
    from.map(|Source { title, program, handle }| {
        let tag = match settings.tag_captures {
            TagCaptures::Program => Some(CaptureTag::Program(program)),
            TagCaptures::WindowTitle => Some(CaptureTag::Name(title.clone())),
            TagCaptures::Off => None,
        };
        let page = settings.remember_pages.then(|| crate::address::of(handle)).flatten();
        CapturedFrom { title, tag, page }
    })
}

/// Copies and saves a picture, and says so. `note` is shown along with it.
pub fn save(
    app: &AppHandle,
    shot: Shot,
    from: Option<CapturedFrom>,
    prefix: &str,
    note: Option<&str>,
    from_window: bool,
) -> Result<()> {
    let settings = app.state::<Vault>().pipeline.settings();
    // First of all, so that it can be pasted right away. The Windows tool has done it already.
    let copies = settings.copy_image_after_capture && settings.capture_tool == CaptureTool::ScreenVault;
    // A busy clipboard must not cost the user the picture.
    let copied = if copies { copy_picture(&shot) } else { Ok(()) };
    let size = format!("{} × {}", shot.width, shot.height);
    let picture = miniature(&shot, settings.after_capture)?;
    let pixels = settings.copy_text_after_capture.then(|| shot.rgba.clone());
    let (width, height) = (shot.width, shot.height);
    let id = app.state::<Vault>().pipeline.add_image(shot.rgba, width, height, prefix, from.as_ref())?;
    let body = if copies && copied.is_ok() { format!("{size}, copied") } else { size };
    announce(app, "Screenshot saved", body, note, from, picture, id, from_window);
    if let Some(rgba) = pixels {
        copy_text_in(app, &Shot { rgba, width, height }, false)?;
    }
    copied
}

#[allow(clippy::too_many_arguments)]
fn announce(
    app: &AppHandle,
    title: &str,
    mut body: String,
    note: Option<&str>,
    from: Option<CapturedFrom>,
    mut picture: Option<Shot>,
    id: i64,
    from_window: bool,
) {
    let settings = app.state::<Vault>().pipeline.settings();
    if from_window {
        // Already visible again, and it reports the capture itself.
        if let Some(n) = note {
            let _ = app.emit("capture-note", n);
        }
    } else if let (AfterCapture::Pin, Some(picture)) = (settings.after_capture, &mut picture) {
        let picture = std::mem::replace(picture, Shot { rgba: Vec::new(), width: 0, height: 0 });
        if let Some(s) = &app.state::<Vault>().snipper {
            s.pin(Pin { id, picture });
        }
        // What would otherwise be missed, such as the end of a recording at its limit.
        if let Some(n) = note {
            card(app, title, n, None, Some(id));
        }
    } else if picture.is_some() || note.is_some() {
        if let Some(n) = note {
            body = format!("{body}\n{n}");
        } else if let Some(CaptureTag::Program(name) | CaptureTag::Name(name)) = from.and_then(|f| f.tag) {
            body = format!("{body}\n{name}");
        }
        card(app, title, &body, picture, Some(id));
    }
    let _ = app.emit("captured", id);
}

// ---------------------------------------------------------------- scrolling and recording

/// Runs something that takes a while on the living screen, with a border and a panel around it.
fn session<T>(
    app: &AppHandle,
    mut hud: Hud,
    busy: Option<Busy>,
    work: impl FnOnce(&std::sync::mpsc::Receiver<HudButton>, &snip::Snipper) -> Result<T>,
) -> Result<T> {
    let vault = app.state::<Vault>();
    let Some(snipper) = &vault.snipper else { return Err(Error::Invalid("The capture tool is not running.".into())) };
    /// Removes the border and panel even if the work fails in an unexpected way.
    struct Ended<'a>(&'a Vault, &'a snip::Snipper, Option<Busy>);
    impl Drop for Ended<'_> {
        fn drop(&mut self) {
            self.1.hide_hud();
            *self.0.session_ended.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
            *self.0.session.lock().unwrap_or_else(|e| e.into_inner()) = None;
            self.2.take();
        }
    }
    let (clicks, buttons) = channel();
    *vault.session.lock().unwrap() = Some(clicks.clone());
    let _ended = Ended(&vault, snipper, busy);
    hud.accent = accent(&vault.pipeline.settings());
    snipper.show_hud(hud, clicks);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&buttons, snipper)))
        .unwrap_or_else(|_| Err(Error::Invalid("Something went wrong while recording.".into())))
}

fn scroll_through(
    app: &AppHandle,
    area: Rect,
    from: Option<Source>,
    from_window: bool,
    busy: Option<Busy>,
) -> Result<()> {
    let buttons = vec![(HudButton::Done, "Done"), (HudButton::Cancel, "Discard")];
    let hud = Hud { area, text: "Scrolling".into(), buttons, accent: 0, border: true, microphone: false };
    let long = session(app, hud, busy, |buttons, snipper| {
        scroll::capture(area, buttons, &|height| snipper.set_hud_text(format!("Scrolling: {height} px")))
    })?;
    let Some(long) = long else { return Ok(()) };
    let shot = Shot { rgba: long.rgba, width: long.width, height: long.height };
    save(app, shot, captured_from(app, from), "Scroll", long.note, from_window)
}

fn record_area(
    app: &AppHandle,
    area: Rect,
    gif: bool,
    from: Option<Source>,
    window: Option<isize>,
    from_window: bool,
    busy: Option<Busy>,
) -> Result<()> {
    let vault = app.state::<Vault>();
    let settings = vault.pipeline.settings();
    // A clicked window is followed wherever it goes, where Windows can do that.
    let follow = window.filter(|_| snip::follow::supported());
    std::fs::create_dir_all(&settings.cache_dir)?;
    let name = format!("recording-{}.{}", screenvault_core::now_ms(), if gif { "gif" } else { "mp4" });
    let file = settings.cache_dir.join(name);
    let options = record::Options {
        area,
        gif,
        fps: settings.record_fps,
        quality: settings.video_quality,
        sound: settings.record_sound,
        microphone: settings.record_microphone,
        follow,
        pointer: settings.record_pointer,
        clicks: settings.record_clicks,
        keys: settings.record_keys,
    };
    let clock = |s: u64| format!("{}:{:02}", s / 60, s % 60);
    let limit = if gif { record::GIF_LIMIT } else { record::VIDEO_LIMIT }.as_secs();
    let buttons = vec![(HudButton::Done, "Stop and save"), (HudButton::Cancel, "Discard")];
    // The microphone is shown while it may hear you, so that it never does so unnoticed.
    let microphone = settings.record_microphone && !gif;
    let hud = Hud { area, text: "Recording".into(), buttons, accent: 0, border: follow.is_none(), microphone };
    let recorded = session(app, hud, busy, |buttons, snipper| {
        let recorded = record::record(&options, &file, buttons, &|seconds| {
            // The limit is mentioned once it matters.
            let left = limit.saturating_sub(seconds);
            let rest = if gif || left <= 60 { format!(" of {}", clock(limit)) } else { String::new() };
            snipper.set_hud_text(format!("Recording {}{rest}", clock(seconds)));
        })?;
        if gif && recorded.is_some() {
            let shrink = |percent| {
                snipper.show_progress(format!("Making it smaller: {percent}%"));
                !vault.quitting.load(Ordering::Acquire)
            };
            // The recording is complete as it is, only larger.
            if let Err(e) = animation::fit(&file, settings.gif_size as u64 * 1_000_000, &shrink) {
                eprintln!("the GIF stays large: {e}");
            }
        }
        Ok(recorded)
    });
    let (length, problem) = match recorded {
        Ok(Some(r)) => (r.length, r.note),
        other => {
            let _ = std::fs::remove_file(&file);
            return other.map(drop);
        }
    };
    let from = captured_from(app, from);
    let id = vault.pipeline.add_recording(&file, length, from.as_ref())?;
    let path = library::locate(&vault.db, id)?.0;
    let picture = imaging::decode(&path).and_then(|i| small_picture(i, settings.after_capture)).unwrap_or_default();
    let size = std::fs::metadata(&path).map_or(0, |m| m.len()) as f64 / 1e6;
    let mut body = format!("{}, {size:.1} MB", clock((length as u64 + 500) / 1000));
    if settings.copy_image_after_capture && copy_file(&path).is_ok() {
        body += ", copied";
    }
    // Otherwise it would look as if it had ended by itself.
    let at_limit = length as u64 >= limit * 1000;
    let note = at_limit.then_some(if gif { "GIFs end after one minute." } else { "Videos end after 30 minutes." }).or(problem);
    announce(app, "Recording saved", body, note, from, picture, id, from_window);
    Ok(())
}

// ---------------------------------------------------------------- clipboard and confirmation

/// Copies the text in an image. `report`: say so even if there is none.
fn copy_text_in(app: &AppHandle, shot: &Shot, report: bool) -> Result<bool> {
    let language = app.state::<Vault>().pipeline.settings().ocr_language;
    let image = imaging::from_rgba(shot.rgba.clone(), shot.width, shot.height)?;
    let text = ocr::open(&language)?.recognize(&image)?;
    if text.is_empty() {
        if report {
            card(app, "No text found", "There was no readable text in that area.", None, None);
        }
        return Ok(false);
    }
    copy(|c| c.set_text(text.clone()))?;
    if report {
        card(app, "Text copied", &text.chars().take(160).collect::<String>(), None, None);
    }
    Ok(true)
}

#[derive(serde::Serialize)]
pub struct Copied {
    rows: usize,
    columns: usize,
}

impl Copied {
    fn describe(&self) -> String {
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        format!("{}, {}. Paste it into Excel or Google Sheets.", plural(self.rows, "row", "rows"), plural(self.columns, "column", "columns"))
    }
}

/// Copies the table in a picture: as HTML, which spreadsheets paste as cells, and as tab-separated text.
pub fn copy_table_of(app: &AppHandle, image: &imaging::Picture) -> Result<Copied> {
    let language = app.state::<Vault>().pipeline.settings().ocr_language;
    let rows = screenvault_core::table::from_words(&ocr::open(&language)?.words(image)?);
    if rows.is_empty() {
        return Err(Error::Invalid("There was no readable text in it.".into()));
    }
    let (html, text) = (screenvault_core::table::to_html(&rows), screenvault_core::table::to_tsv(&rows));
    copy(|c| c.set_html(html, Some(text)))?;
    Ok(Copied { columns: rows.iter().map(Vec::len).max().unwrap_or(0), rows: rows.len() })
}

fn copy(f: impl FnOnce(&mut arboard::Clipboard) -> std::result::Result<(), arboard::Error>) -> Result<()> {
    let copied = arboard::Clipboard::new().and_then(|mut c| f(&mut c));
    if copied.is_ok() {
        crate::print_screen::copied_by_us(); // a whole screen copied here is not the Print Screen key
    }
    copied.map_err(|e| Error::Invalid(format!("The clipboard could not be used: {e}")))
}

pub fn copy_picture(shot: &Shot) -> Result<()> {
    let (width, height) = (shot.width as usize, shot.height as usize);
    copy(|c| c.set_image(arboard::ImageData { width, height, bytes: shot.rgba.as_slice().into() }))
}

/// Copies a file itself, as Explorer does. Programs then paste it as an attachment.
pub fn copy_file(path: &std::path::Path) -> Result<()> {
    copy(|c| c.set().file_list(&[path]))
}

fn miniature(shot: &Shot, after: AfterCapture) -> Result<Option<Shot>> {
    if after == AfterCapture::Nothing {
        return Ok(None);
    }
    let image = imaging::from_rgba(shot.rgba.clone(), shot.width, shot.height)?;
    small_picture(image, after)
}

/// The picture for the pin or the card shown after a capture.
pub fn small_picture(image: screenvault_core::imaging::Picture, after: AfterCapture) -> Result<Option<Shot>> {
    let (w, h) = match after {
        AfterCapture::Pin => (LARGEST_PICTURE, LARGEST_PICTURE),
        AfterCapture::Card => (324, 216),
        AfterCapture::Nothing => return Ok(None),
    };
    // Of very long pictures only the top, or nothing could be made out.
    let image = image.crop_imm(0, 0, image.width(), image.height().min(image.width() * 2));
    let small = if image.width() <= w && image.height() <= h { image.into_rgba8() } else { image.thumbnail(w, h).into_rgba8() };
    Ok(Some(Shot { width: small.width(), height: small.height(), rgba: small.into_raw() }))
}

/// Confirms something the user would otherwise not see, as another program is in front.
pub fn card(app: &AppHandle, title: &str, body: &str, picture: Option<Shot>, opens: Option<i64>) {
    if let Some(s) = &app.state::<Vault>().snipper {
        // Line by line: a line may be a program's name, which stays as it is.
        let body = body.lines().map(|l| screenvault_core::i18n::tr(l).into_owned()).collect::<Vec<_>>().join("\n");
        s.show(Card { title: title.into(), body, picture, opens });
    }
}

pub fn read_clipboard_image() -> std::result::Result<Shot, arboard::Error> {
    let img = arboard::Clipboard::new()?.get_image()?;
    Ok(Shot { width: img.width as u32, height: img.height as u32, rgba: img.bytes.into_owned() })
}

/// Adds the image currently on the clipboard, when the user asks for it.
pub fn paste(app: &AppHandle) -> Result<i64> {
    match read_clipboard_image() {
        Ok(s) => app.state::<Vault>().pipeline.add_image(s.rgba, s.width, s.height, "Pasted", None),
        Err(arboard::Error::ContentNotAvailable) => {
            Err(Error::Invalid("There is no image on the clipboard.".into()))
        }
        Err(e) => Err(Error::Invalid(format!("The clipboard could not be read: {e}"))),
    }
}
