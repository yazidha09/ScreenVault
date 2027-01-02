//! Step guides. While one is being made, every click takes a picture of the screen it happened on and
//! notes what was clicked, the way screen readers name it. At the end the steps become one long picture:
//! each with its number, a line such as “Click “Save””, the program, and a ring where the click was.
//!
//! Only clicks count: nothing that is typed is noted. Everything stays on this computer.

use crate::clicks::ring;
use crate::snip::screen::Pointer;
use crate::snip::{Canvas, Font, HudButton, Rect, Shot};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetDoubleClickTime, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;

/// More would make a picture too long to read, and take a lot of memory meanwhile.
pub const MOST: usize = 30;
/// Pictures of wider screens are made smaller, to this width.
const WIDEST: i32 = 1600;
const POLL: Duration = Duration::from_millis(8);
/// A program that does not say in time what is under the pointer is not waited for.
const PATIENCE: Duration = Duration::from_millis(600);
/// Longer names are cut: they are usually whole paragraphs, not buttons.
const LONGEST_NAME: usize = 60;

const PAGE: u32 = 0xeef0f3;
const INK: u32 = 0x1d2025;
const MUTED: u32 = 0x5f6673;
const EDGE: u32 = 0xd5d8de;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Click,
    Double,
    Right,
}

pub struct Step {
    /// The screen, made smaller if it was wide.
    picture: Canvas,
    /// Where the click was, in the picture.
    at: (i32, i32),
    /// How large the screen's text is in the picture, 1 for 100%.
    scale: f32,
    kind: Kind,
    /// What was clicked, such as "Save".
    target: Option<String>,
    /// The program, such as "Notepad".
    program: Option<String>,
    /// For telling a double click from two clicks.
    when: Instant,
    on_desktop: (i32, i32),
}

/// The line that says what to do.
pub fn caption(kind: Kind, target: Option<&str>) -> String {
    let verb = match kind {
        Kind::Click => "Click",
        Kind::Double => "Double-click",
        Kind::Right => "Right-click",
    };
    match target {
        Some(t) => format!("{verb} “{t}”"),
        None => format!("{verb} here"),
    }
}

/// What the panel says while steps are added.
pub fn progress(count: usize) -> String {
    match count {
        1 => "Step guide: 1 step".into(),
        n => format!("Step guide: {n} steps"),
    }
}

/// A name fit for a caption: on one line, not too long, and not merely the window's own title.
fn clean(name: &str, title: &str) -> Option<String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name == title.trim() {
        return None;
    }
    if name.chars().count() > LONGEST_NAME {
        return Some(name.chars().take(LONGEST_NAME - 3).collect::<String>().trim_end().to_owned() + "…");
    }
    Some(name)
}

fn held(key: i32) -> bool {
    // SAFETY: plain query.
    unsafe { GetAsyncKeyState(key) as u16 & 0x8000 != 0 }
}

/// Adds a step for every click until Done or Discard is pressed, or there are `MOST` steps.
/// `counted` is told how many there are. `None` if the guide was discarded.
pub fn record(buttons: &Receiver<HudButton>, counted: &dyn Fn(usize)) -> Option<Vec<Step>> {
    // SAFETY: plain queries.
    let (swapped, double_time, double_reach) = unsafe {
        (GetSystemMetrics(SM_SWAPBUTTON) != 0, GetDoubleClickTime(), GetSystemMetrics(SM_CXDOUBLECLK))
    };
    // The keys of the primary and the secondary button, which left-handed people swap.
    let keys = if swapped { [VK_RBUTTON, VK_LBUTTON] } else { [VK_LBUTTON, VK_RBUTTON] }.map(|k| k.0 as i32);
    let mut down = keys.map(held);
    let namer = Namer::start();
    let mut steps: Vec<Step> = Vec::new();
    loop {
        match buttons.recv_timeout(POLL) {
            Ok(HudButton::Done) => return Some(steps),
            Ok(HudButton::Cancel) | Err(RecvTimeoutError::Disconnected) => return None,
            Ok(HudButton::Undo) => {
                // A click that was a mistake.
                steps.pop();
                counted(steps.len());
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        for (i, key) in keys.into_iter().enumerate() {
            let pressed = held(key);
            let new = pressed && !down[i];
            down[i] = pressed;
            if !new {
                continue;
            }
            let mut p = POINT::default();
            // SAFETY: plain query.
            if unsafe { GetCursorPos(&mut p) }.is_err() || is_ours(p) {
                continue;
            }
            let kind = if i == 0 { Kind::Click } else { Kind::Right };
            if let Some(last) = steps.last_mut() {
                let close = (last.on_desktop.0 - p.x).abs() <= double_reach && (last.on_desktop.1 - p.y).abs() <= double_reach;
                if kind == Kind::Click && last.kind == Kind::Click && close && last.when.elapsed().as_millis() <= double_time as u128 {
                    last.kind = Kind::Double;
                    continue;
                }
            }
            match take(p, &namer, kind) {
                Ok(step) => {
                    steps.push(step);
                    counted(steps.len());
                }
                Err(e) => eprintln!("step not taken: {}", e.message()),
            }
            if steps.len() >= MOST {
                return Some(steps);
            }
        }
    }
}

/// A click on ScreenVault's own panel, pins or cards is not a step.
fn is_ours(p: POINT) -> bool {
    // SAFETY: plain queries with a buffer of the size given.
    unsafe {
        let root = GetAncestor(WindowFromPoint(p), GA_ROOT);
        let mut class = [0u16; 64];
        let n = GetClassNameW(root, &mut class) as usize;
        String::from_utf16_lossy(&class[..n]).starts_with("ScreenVault")
    }
}

/// The screen at `p`, at once, then what is there.
fn take(p: POINT, namer: &Namer, kind: Kind) -> windows::core::Result<Step> {
    let when = Instant::now();
    // SAFETY: plain queries; the screen's device context is released right after the copy.
    let (picture, monitor, scale) = unsafe {
        let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(monitor, &mut info).ok()?;
        let area = Rect::from(info.rcMonitor);
        let canvas = Canvas::new(area.width(), area.height())?;
        let screen = GetDC(None);
        let copied = BitBlt(canvas.dc, 0, 0, area.width(), area.height(), Some(screen), area.left, area.top, SRCCOPY);
        ReleaseDC(None, screen);
        copied?;
        Pointer::now().draw(&canvas, &area);
        (canvas, area, crate::snip::scale_at((p.x, p.y)))
    };
    let (picture, factor) = if picture.width > WIDEST {
        let factor = WIDEST as f32 / picture.width as f32;
        let small = Canvas::new(WIDEST, (picture.height as f32 * factor).round() as i32)?;
        picture.shrink_to(&small);
        (small, factor)
    } else {
        (picture, 1.0)
    };
    let at = (((p.x - monitor.left) as f32 * factor) as i32, ((p.y - monitor.top) as f32 * factor) as i32);
    let (title, program) = window_at(p);
    let target = namer.name_at(p).and_then(|n| clean(&n, &title));
    Ok(Step { picture, at, scale: scale * factor, kind, target, program, when, on_desktop: (p.x, p.y) })
}

/// The title of the window at `p`, and the name of its program; none for the desktop and the taskbar.
fn window_at(p: POINT) -> (String, Option<String>) {
    // SAFETY: plain queries with buffers of the size given.
    unsafe {
        let root = GetAncestor(WindowFromPoint(p), GA_ROOT);
        if root.is_invalid() {
            return (String::new(), None);
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(root, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        let mut title = [0u16; 512];
        let n = GetWindowTextW(root, &mut title) as usize;
        let title = String::from_utf16_lossy(&title[..n]);
        let program = match class.as_str() {
            "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" => Some("Taskbar".to_owned()),
            "Progman" | "WorkerW" => Some("Desktop".to_owned()),
            _ => Some(crate::program::name_of(root, &title)).filter(|n| !n.is_empty()),
        };
        (title, program)
    }
}

/// Asks what is under the pointer, on a thread of its own, so that a program that does not answer holds
/// nothing up.
struct Namer {
    ask: Sender<(POINT, Sender<Option<String>>)>,
}

impl Namer {
    fn start() -> Self {
        let (ask, questions) = channel::<(POINT, Sender<Option<String>>)>();
        std::thread::spawn(move || {
            use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
            use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
            // SAFETY: COM objects created, used and released on this thread, before it is uninitialised.
            unsafe {
                let ready = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                if let Ok(ui) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
                    // Browsers and apps made like them name their buttons only once something has asked: ask
                    // now, so that the first click already gets its name.
                    let mut here = POINT::default();
                    if GetCursorPos(&mut here).is_ok() {
                        let _ = ui.ElementFromPoint(here).and_then(|e| e.CurrentName());
                    }
                    let front = GetForegroundWindow();
                    if !front.is_invalid() {
                        let _ = ui.ElementFromHandle(front).and_then(|e| e.CurrentName());
                    }
                    for (p, reply) in questions {
                        let name = ui.ElementFromPoint(p).and_then(|e| e.CurrentName()).map(|n| n.to_string());
                        let _ = reply.send(name.ok());
                    }
                }
                if ready {
                    CoUninitialize();
                }
            }
        });
        Self { ask }
    }

    fn name_at(&self, p: POINT) -> Option<String> {
        let (reply, answer) = channel();
        self.ask.send((p, reply)).ok()?;
        answer.recv_timeout(PATIENCE).ok().flatten()
    }
}

fn on_accent(accent: u32) -> u32 {
    let (r, g, b) = (accent >> 16 & 255, accent >> 8 & 255, accent & 255);
    if r * 3 + g * 6 + b > 1_150 { 0x0c0e1a } else { 0xffffff }
}

fn to_rgba(canvas: &Canvas) -> Vec<u8> {
    canvas.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect()
}

/// The guide as one long picture.
pub fn compose(steps: &[Step], accent: u32) -> windows::core::Result<Shot> {
    let pad = 28;
    let width = steps.iter().map(|s| s.picture.width).max().unwrap_or(800) + 2 * pad;
    let mut parts = Vec::with_capacity(steps.len() + 1);

    let head = Canvas::new(width, 96)?;
    head.fill(&head.bounds(), PAGE);
    let line = Rect { left: pad, right: width - pad, top: 26, bottom: 64 };
    head.text("Step guide", &line, &Font::new(32, true), INK, DT_SINGLELINE | DT_VCENTER);
    let count = if steps.len() == 1 { "1 step".to_owned() } else { format!("{} steps", steps.len()) };
    let after = pad + head.text_width("Step guide", &Font::new(32, true)) + 16;
    let line = Rect { left: after, ..line };
    head.text(&count, &line, &Font::new(20, false), MUTED, DT_SINGLELINE | DT_VCENTER);
    parts.push((to_rgba(&head), width as u32, head.height as u32));

    let (number, action, place) = (Font::new(20, true), Font::new(21, true), Font::new(16, false));
    let band = 72;
    for (i, step) in steps.iter().enumerate() {
        let picture = &step.picture;
        let mut part = Canvas::new(width, band + picture.height + 2 + pad)?;
        part.fill(&part.bounds(), PAGE);
        let disc = Rect::new(pad, 16, 40, 40);
        let (w, h) = (part.width, part.height);
        ring(part.pixels_mut(), w, h, (disc.left as f32 + 20.0, disc.top as f32 + 20.0), 20.0, None, accent, 1.0);
        part.text(&(i + 1).to_string(), &disc, &number, on_accent(accent), DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        let left = disc.right + 16;
        let what = caption(step.kind, step.target.as_deref());
        let (top, bottom) = if step.program.is_some() { (12, 40) } else { (16, 56) };
        let line = Rect { left, right: width - pad, top, bottom };
        part.text(&what, &line, &action, INK, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        if let Some(program) = &step.program {
            let line = Rect { top: 40, bottom: 62, ..line };
            part.text(program, &line, &place, MUTED, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        }
        let frame = Rect::new(pad, band, picture.width + 2, picture.height + 2);
        part.fill(&frame, EDGE);
        let inside = Rect::new(pad + 1, band + 1, picture.width, picture.height);
        // SAFETY: both canvases are alive.
        unsafe {
            let _ = BitBlt(part.dc, inside.left, inside.top, picture.width, picture.height, Some(picture.dc), 0, 0, SRCCOPY);
        }
        let s = step.scale.max(0.5);
        let center = ((inside.left + step.at.0) as f32, (inside.top + step.at.1) as f32);
        let (w, h) = (part.width, part.height);
        ring(part.pixels_mut(), w, h, center, 26.0 * s, None, accent, 0.18);
        ring(part.pixels_mut(), w, h, center, 26.0 * s, Some(4.0 * s), accent, 1.0);
        parts.push((to_rgba(&part), width as u32, part.height as u32));
    }
    let (rgba, width, height) = screenvault_core::imaging::stack(&parts, 0, [0xee, 0xf0, 0xf3, 255]);
    Ok(Shot { rgba, width, height })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captions_say_what_to_do() {
        assert_eq!(caption(Kind::Click, Some("Save")), "Click “Save”");
        assert_eq!(caption(Kind::Double, Some("Recycle Bin")), "Double-click “Recycle Bin”");
        assert_eq!(caption(Kind::Right, None), "Right-click here");
        assert_eq!(progress(1), "Step guide: 1 step");
        assert_eq!(progress(12), "Step guide: 12 steps");
    }

    #[test]
    fn names_are_short_and_say_something() {
        assert_eq!(clean("  Save\n as ", "Notepad").as_deref(), Some("Save as"));
        assert_eq!(clean("Untitled - Notepad", "Untitled - Notepad"), None, "the window's own title");
        assert_eq!(clean("   ", "x"), None);
        let long = "word ".repeat(30);
        let cut = clean(&long, "x").unwrap();
        assert!(cut.ends_with('…') && cut.chars().count() <= LONGEST_NAME, "{cut}");
    }

    fn step(w: i32, h: i32, at: (i32, i32), kind: Kind, target: Option<&str>) -> Step {
        let mut picture = Canvas::new(w, h).unwrap();
        picture.pixels_mut().fill(0x202020);
        Step {
            picture,
            at,
            scale: 1.0,
            kind,
            target: target.map(Into::into),
            program: Some("Notepad".into()),
            when: Instant::now(),
            on_desktop: at,
        }
    }

    #[test]
    fn the_guide_is_every_step_under_the_one_before_with_a_ring_where_it_was_clicked() {
        let steps = [step(800, 450, (400, 200), Kind::Click, Some("File")), step(600, 300, (100, 100), Kind::Right, None)];
        let shot = compose(&steps, 0xff0000).unwrap();
        assert_eq!(shot.width, 800 + 56);
        assert_eq!(shot.height, 96 + (72 + 450 + 2 + 28) + (72 + 300 + 2 + 28));
        let pixel = |x: u32, y: u32| {
            let i = ((y * shot.width + x) * 4) as usize;
            u32::from_be_bytes([0, shot.rgba[i], shot.rgba[i + 1], shot.rgba[i + 2]])
        };
        // The first picture starts under the title and the first caption, inside a thin frame.
        let top = 96 + 72 + 1;
        assert_eq!(pixel(28 + 1 + 10, top + 10), 0x202020);
        // The ring: red on its edge, the picture in its middle with a little red over it.
        let (cx, cy) = (28 + 1 + 400, top + 200);
        assert!(pixel(cx + 24, cy) >> 16 > 0xd0, "edge {:06x}", pixel(cx + 24, cy));
        let middle = pixel(cx, cy);
        assert!(middle >> 16 & 255 > 0x30 && middle >> 8 & 255 <= 0x20, "middle {middle:06x}");
        // The number of the first step, in a red disc beside its caption.
        assert!(pixel(28 + 4, 96 + 36) >> 16 > 0xd0);
        // To look at: SCREENVAULT_DUMP=guide.ppm
        if let Ok(file) = std::env::var("SCREENVAULT_DUMP") {
            let mut out = format!("P6 {} {} 255\n", shot.width, shot.height).into_bytes();
            out.extend(shot.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]));
            std::fs::write(file, out).unwrap();
        }
    }

    /// Real clicks become steps: one, a double one, a right one, and one taken back with Undo step. Clicks on the screen, so run it with a test
    /// picture covering the screen. SCREENVAULT_DUMP=guide.ppm to look at the guide.
    #[test]
    #[ignore = "clicks on the screen"]
    fn clicks_become_steps() {
        use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        // SAFETY: plain calls; inputs are complete structures.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let mut before = POINT::default();
        // SAFETY: plain query.
        unsafe { GetCursorPos(&mut before).unwrap() };
        let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        let (press, buttons) = channel();
        let clicker = std::thread::spawn(move || {
            let click = |x: i32, y: i32, down: MOUSE_EVENT_FLAGS, up: MOUSE_EVENT_FLAGS| {
                unsafe { SetCursorPos(x, y).unwrap() };
                let input = |flags| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } } };
                // Held as long as a finger does, not for a moment shorter than ScreenVault looks.
                unsafe { SendInput(&[input(down)], size_of::<INPUT>() as i32) };
                std::thread::sleep(Duration::from_millis(50));
                unsafe { SendInput(&[input(up)], size_of::<INPUT>() as i32) };
                std::thread::sleep(Duration::from_millis(60));
            };
            let pause = || std::thread::sleep(Duration::from_millis(900));
            std::thread::sleep(Duration::from_millis(400));
            click(w / 3, h / 3, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP);
            pause();
            click(w * 2 / 3, h / 3, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP);
            click(w * 2 / 3, h / 3, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP);
            pause();
            click(w / 2, h * 2 / 3, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP);
            pause();
            click(w / 4, h * 3 / 4, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP);
            pause();
            // That last one was a mistake.
            press.send(HudButton::Undo).unwrap();
            pause();
            press.send(HudButton::Done).unwrap();
        });
        let counted = std::cell::Cell::new(0);
        let steps = record(&buttons, &|n| counted.set(n)).expect("not discarded");
        clicker.join().unwrap();
        unsafe { SetCursorPos(before.x, before.y).unwrap() };
        let kinds: Vec<Kind> = steps.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, [Kind::Click, Kind::Double, Kind::Right]);
        assert_eq!(counted.get(), 3);
        let scale = crate::snip::scale_at((w / 3, h / 3));
        let expected = ((w / 3) as f32 * steps[0].picture.width as f32 / w as f32) as i32;
        assert!((steps[0].at.0 - expected).abs() <= 2, "{} vs {expected} at {scale}", steps[0].at.0);
        for s in &steps {
            println!("{:?}: {:?} in {:?}", s.kind, s.target, s.program);
        }
        let shot = compose(&steps, 0x7c8cff).unwrap();
        if let Ok(file) = std::env::var("SCREENVAULT_DUMP") {
            let mut out = format!("P6 {} {} 255\n", shot.width, shot.height).into_bytes();
            out.extend(shot.rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]));
            std::fs::write(file, out).unwrap();
        }
    }
}
