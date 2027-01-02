//! ScreenVault's own capture tool.
//!
//! One thread owns a few hidden windows that exist from startup: the full-desktop overlay, the small
//! card shown after a capture, and the border and panel shown while recording or scrolling. Opening the overlay therefore only means copying the screen and
//! showing a window; no program has to start and the clipboard is not involved.

mod countdown;
pub mod follow;
mod gdi;
mod geometry;
mod hud;
mod ink;
mod overlay;
mod pin;
pub mod screen;
pub mod sound;

pub use gdi::{Canvas, Font};
use gdi::Wide;
pub use geometry::Rect;
pub use hud::Hud;
pub use pin::{Pin, LARGEST_PICTURE};
use hud::HudView;
use overlay::{Monitor, Overlay, Window};
use screenvault_core::Error;
use std::cell::RefCell;
use std::sync::mpsc::{channel, Receiver, Sender};
use windows::core::{Result, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_WORK: u32 = WM_APP;
const WM_LOST_FOCUS: u32 = WM_APP + 1;
const TIMER: usize = 1;
const CARD_VISIBLE_MS: u32 = 3_200;
const FADE_STEP: u8 = 24;

pub struct Shot {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// What to do with the area the user selects.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Image,
    /// Draw on it before it is saved.
    Edit,
    /// Only copy the text in it; the image is not kept.
    Text,
    /// Only copy the table in it, as rows and columns.
    Table,
    /// Scroll through it and join everything into one long picture.
    Scroll,
    Video,
    Gif,
}

impl Mode {
    /// These need an area of the screen rather than a picture of it.
    fn is_live(self) -> bool {
        matches!(self, Mode::Scroll | Mode::Video | Mode::Gif)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HudButton {
    Done,
    Cancel,
    /// Takes back the last step of a step guide.
    Undo,
}

/// The window a picture shows.
#[derive(Clone)]
pub struct Source {
    pub title: String,
    pub program: String,
    /// The window itself, to ask it more (see address.rs).
    pub handle: isize,
}

pub enum Picked {
    Image { shot: Shot, mode: Mode, from: Option<Source> },
    /// Part of the desktop, in its coordinates, for the modes that work on the living screen.
    /// `window`: a window was clicked, to be followed wherever it goes while it is recorded.
    Area { area: Rect, mode: Mode, from: Option<Source>, window: Option<isize> },
    /// `#RRGGBB`
    Color(String),
    /// What the ruler measured, as "240 px".
    Length(String),
    /// Close, wait for the timer, then open again in this mode (key D).
    Timer(Mode),
    /// Several parts marked with Ctrl, in order; `together`: joined into one picture.
    Parts { parts: Vec<(Shot, Option<Source>)>, together: bool },
    Cancelled,
}

/// Small confirmation in the corner of the screen.
pub struct Card {
    pub title: String,
    pub body: String,
    /// Small enough to be shown as it is.
    pub picture: Option<Shot>,
    /// Screenshot to open when the card is clicked.
    pub opens: Option<i64>,
}

enum Work {
    Pick { mode: Mode, accent: u32, reply: Sender<Picked> },
    Card(Card),
    Pin(Pin),
    ShowHud { hud: Hud, clicks: Sender<HudButton> },
    HudText(String),
    /// The end has been asked for; the panel only waits for the file.
    HudSaving,
    /// How far the saving is.
    HudProgress(String),
    HideHud,
    /// The same key again while the capture screen is open: the whole screen under the pointer.
    TakeScreen,
    /// The screen under the pointer, at once, with nothing shown.
    Grab(Sender<Option<(Shot, Option<Source>)>>),
    /// Counts down before a capture (countdown.rs); answers false if it was cancelled.
    Countdown { seconds: u32, accent: u32, reply: Sender<bool> },
    /// Drawing on the live screen (ink.rs).
    Ink { accent: u32 },
}

/// Handle to the capture thread.
pub struct Snipper {
    work: Sender<Work>,
    /// The overlay window, as a number because window handles are not `Send`.
    window: isize,
}

impl Snipper {
    /// `open` is called with the id of the screenshot whose card was clicked, `capture` when the drawing on
    /// the screen asks for a screenshot.
    pub fn start(open: impl Fn(i64) + Send + 'static, capture: impl Fn() + Send + 'static) -> std::result::Result<Self, Error> {
        let (work, inbox) = channel();
        let (ready, started) = channel();
        std::thread::Builder::new().name("sv-snip".into()).spawn(move || match create_windows() {
            Ok([window, card, border, panel]) => {
                STATE.set(Some(State {
                    window,
                    card,
                    border,
                    panel,
                    inbox,
                    open: Box::new(open),
                    capture: Box::new(capture),
                    ink: None,
                    countdown: None,
                    pick: None,
                    last: None,
                    shown: None,
                    hud: None,
                    pins: Vec::new(),
                }));
                let _ = ready.send(Ok(window.0 as isize));
                message_loop();
            }
            Err(e) => drop(ready.send(Err(e.message()))),
        })?;
        match started.recv() {
            Ok(Ok(window)) => Ok(Self { work, window }),
            Ok(Err(e)) => Err(Error::Invalid(format!("The capture tool could not start: {e}"))),
            Err(_) => Err(Error::Invalid("The capture tool could not start.".into())),
        }
    }

    fn send(&self, work: Work) {
        if self.work.send(work).is_ok() {
            // SAFETY: posting to a window that has gone away fails without harm.
            let _ = unsafe { PostMessageW(Some(HWND(self.window as *mut _)), WM_WORK, WPARAM(0), LPARAM(0)) };
        }
    }

    /// Lets the user pick something; blocks until they have. `accent` is `0xRRGGBB`.
    pub fn pick(&self, mode: Mode, accent: u32) -> Picked {
        let (reply, result) = channel();
        self.send(Work::Pick { mode, accent, reply });
        result.recv().unwrap_or(Picked::Cancelled)
    }

    pub fn show(&self, card: Card) {
        self.send(Work::Card(card));
    }

    /// Pins a screenshot to the screen until the user closes it.
    pub fn pin(&self, pin: Pin) {
        self.send(Work::Pin(pin));
    }

    /// Shows the border and panel of something that is in progress; buttons arrive in `clicks`.
    pub fn show_hud(&self, hud: Hud, clicks: Sender<HudButton>) {
        self.send(Work::ShowHud { hud, clicks });
    }

    pub fn set_hud_text(&self, text: String) {
        self.send(Work::HudText(text));
    }

    pub fn show_saving(&self) {
        self.send(Work::HudSaving);
    }

    pub fn show_progress(&self, text: String) {
        self.send(Work::HudProgress(text));
    }

    pub fn hide_hud(&self) {
        self.send(Work::HideHud);
    }

    /// While the capture screen is open: takes the whole screen under the pointer, as `F` does.
    /// Starts drawing on the live screen, or brings the drawing back.
    pub fn ink(&self, accent: u32) {
        self.send(Work::Ink { accent });
    }

    /// Counts down on the screen; blocks until it is over. False if the user pressed Esc.
    pub fn countdown(&self, seconds: u32, accent: u32) -> bool {
        let (reply, result) = channel();
        self.send(Work::Countdown { seconds, accent, reply });
        result.recv().unwrap_or(false)
    }

    pub fn take_screen(&self) {
        self.send(Work::TakeScreen);
    }

    /// The screen under the pointer, and the window in front. Blocks until it is taken.
    pub fn grab_screen(&self) -> Option<(Shot, Option<Source>)> {
        let (reply, result) = channel();
        self.send(Work::Grab(reply));
        result.recv().ok().flatten()
    }
}

/// Copies the screen the pointer is on, and names the window in front, for tagging.
fn grab_screen() -> Result<(Shot, Option<Source>)> {
    // SAFETY: plain queries and a copy into a canvas of our own, which frees itself.
    unsafe {
        let mut p = POINT::default();
        GetCursorPos(&mut p)?;
        let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(monitor, &mut info).ok()?;
        let area = Rect::from(info.rcMonitor);
        let (w, h) = (area.width(), area.height());
        let canvas = gdi::Canvas::new(w, h)?;
        let screen = GetDC(None);
        let copied = BitBlt(canvas.dc, 0, 0, w, h, Some(screen), area.left, area.top, SRCCOPY);
        ReleaseDC(None, screen);
        copied?;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for p in canvas.pixels() {
            let [b, g, r, _] = p.to_le_bytes();
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
        let front = GetForegroundWindow();
        let mut title = [0u16; 512];
        let n = GetWindowTextW(front, &mut title) as usize;
        let title = String::from_utf16_lossy(&title[..n]);
        // Taken from ScreenVault's own menu, its window is still in front: that is not what was captured.
        let mut owner = 0;
        GetWindowThreadProcessId(front, Some(&mut owner));
        let ours = owner == windows::Win32::System::Threading::GetCurrentProcessId();
        let source = (!front.is_invalid() && !title.is_empty() && !ours)
            .then(|| Source { program: crate::program::name_of(front, &title), title, handle: front.0 as isize });
        Ok((Shot { rgba, width: w as u32, height: h as u32 }, source))
    }
}

/// The whole monitor the pointer is on, in desktop coordinates.
pub fn screen_under_pointer() -> Rect {
    // SAFETY: plain queries with correctly sized outputs.
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        Rect::from(info.rcMonitor)
    }
}

/// Waits until windows that were just hidden are really gone from the screen.
pub fn wait_for_screen() {
    for _ in 0..2 {
        // SAFETY: no arguments; returns at the next composed frame.
        let _ = unsafe { DwmFlush() };
    }
}

/// Whether a window fades when it is shown or hidden.
pub fn set_animated(window: isize, on: bool) {
    set_dwm_flag(HWND(window as *mut _), DWMWA_TRANSITIONS_FORCEDISABLED, !on);
}

// ---------------------------------------------------------------- the capture thread

struct Pick {
    overlay: Overlay,
    reply: Sender<Picked>,
    /// Desktop position of the overlay's top left corner.
    origin: (i32, i32),
    previous: HWND,
}

struct CardView {
    canvas: Canvas,
    opens: Option<i64>,
    alpha: u8,
}

struct State {
    window: HWND,
    card: HWND,
    border: HWND,
    panel: HWND,
    inbox: Receiver<Work>,
    open: Box<dyn Fn(i64)>,
    pick: Option<Pick>,
    /// Last captured area in desktop coordinates.
    last: Option<Rect>,
    shown: Option<CardView>,
    hud: Option<(HudView, Sender<HudButton>)>,
    /// Oldest first.
    pins: Vec<pin::PinView>,
    capture: Box<dyn Fn()>,
    /// The timer before a capture.
    countdown: Option<countdown::Countdown>,
    /// Drawing on the live screen, while it goes on.
    ink: Option<ink::Ink>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Runs `f` unless the state is in use, which happens when Windows sends a message in the middle of
/// one of our own calls. Those messages need no handling of ours.
fn with_state<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|s| s.try_borrow_mut().ok()?.as_mut().map(f))
}

fn set_dwm_flag(window: HWND, attribute: DWMWINDOWATTRIBUTE, on: bool) {
    let value = BOOL::from(on);
    // SAFETY: `value` is a BOOL, as these attributes require. Failing is harmless.
    let _ = unsafe { DwmSetWindowAttribute(window, attribute, (&raw const value).cast(), size_of::<BOOL>() as u32) };
}

fn create_windows() -> Result<[HWND; 4]> {
    // SAFETY: plain window creation; the strings outlive the calls.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let create = |name: &str, proc: WNDPROC, cursor, ex| -> Result<HWND> {
            let class = Wide::new(name);
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: proc,
                hInstance: instance,
                hCursor: LoadCursorW(None, cursor)?,
                lpszClassName: class.ptr(),
                ..Default::default()
            });
            CreateWindowExW(ex, class.ptr(), class.ptr(), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None)
        };
        let window = create("ScreenVaultCapture", Some(overlay_proc), IDC_CROSS, WS_EX_TOPMOST | WS_EX_TOOLWINDOW)?;
        set_dwm_flag(window, DWMWA_TRANSITIONS_FORCEDISABLED, true);
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
        let card = create("ScreenVaultCard", Some(card_proc), IDC_HAND, ex)?;
        let round = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            card,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const round).cast(),
            size_of_val(&round) as u32,
        );
        // The border lets clicks through to the program below it.
        let border = create("ScreenVaultBorder", Some(border_proc), IDC_ARROW, ex | WS_EX_TRANSPARENT)?;
        let panel = create("ScreenVaultPanel", Some(panel_proc), IDC_HAND, ex)?;
        for w in [border, panel] {
            SetLayeredWindowAttributes(w, Default::default(), 255, LWA_ALPHA)?;
            set_dwm_flag(w, DWMWA_TRANSITIONS_FORCEDISABLED, true);
            hud::hide_from_captures(w);
        }
        pin::register()?;
        ink::register()?;
        countdown::register()?;
        Ok([window, card, border, panel])
    }
}

fn message_loop() {
    let mut msg = MSG::default();
    // SAFETY: standard message loop for this thread's windows.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

impl State {
    fn run_work(&mut self) {
        while let Ok(work) = self.inbox.try_recv() {
            match work {
                Work::Card(card) => self.show_card(card),
                Work::Pin(p) => self.add_pin(p),
                Work::Pick { reply, .. } if self.pick.is_some() => drop(reply.send(Picked::Cancelled)),
                Work::ShowHud { hud, clicks } => self.show_hud(hud, clicks),
                Work::HudText(text) => {
                    if let Some((view, _)) = &mut self.hud {
                        view.set_text(text);
                        self.repaint_panel();
                    }
                }
                Work::HudSaving => self.hud_saving(None),
                Work::HudProgress(text) => self.hud_saving(Some(text)),
                Work::HideHud => self.hide_hud(),
                Work::TakeScreen => {
                    let screen = self.pick.as_ref().filter(|p| matches!(p.overlay.mode, Mode::Image | Mode::Edit));
                    if let Some(area) = screen.map(|p| p.overlay.screen()) {
                        self.take(area);
                    }
                }
                Work::Grab(reply) => {
                    self.hide_card(); // it must not appear in the picture
                    let taken = grab_screen().inspect_err(|e| eprintln!("screen capture failed: {}", e.message()));
                    let _ = reply.send(taken.ok());
                }
                Work::Ink { accent } => self.start_ink(accent),
                Work::Countdown { seconds, accent, reply } => self.start_countdown(seconds, accent, reply),
                Work::Pick { mode, accent, reply } => {
                    self.hide_card(); // it must not appear in the picture
                    if let Err(e) = self.begin(mode, accent, reply) {
                        eprintln!("capture failed: {}", e.message()); // dropping `reply` cancels
                    }
                }
            }
        }
    }

    fn show_hud(&mut self, hud: Hud, clicks: Sender<HudButton>) {
        let center = POINT { x: (hud.area.left + hud.area.right) / 2, y: (hud.area.top + hud.area.bottom) / 2 };
        // SAFETY: plain queries with a correctly sized output.
        let (screen, scale) = unsafe {
            let monitor = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            (Rect::from(info.rcMonitor), monitor_scale(monitor))
        };
        match HudView::show(hud, self.border, self.panel, &screen, scale) {
            Ok(view) => self.hud = Some((view, clicks)),
            Err(e) => eprintln!("panel failed: {}", e.message()),
        }
    }

    fn repaint_panel(&self) {
        // SAFETY: our own window.
        let _ = unsafe { InvalidateRect(Some(self.panel), None, false) };
    }

    /// Answers at once, however long the rest takes: the border goes, and there is nothing to press.
    fn hud_saving(&mut self, progress: Option<String>) {
        let Some((view, _)) = &mut self.hud else { return };
        view.set_saving(progress);
        // SAFETY: our own window.
        let _ = unsafe { ShowWindow(self.border, SW_HIDE) };
        self.repaint_panel();
    }

    fn hide_hud(&mut self) {
        self.hud = None;
        // SAFETY: our own windows.
        unsafe {
            let _ = ShowWindow(self.border, SW_HIDE);
            let _ = ShowWindow(self.panel, SW_HIDE);
        }
    }

    fn begin(&mut self, mode: Mode, accent: u32, reply: Sender<Picked>) -> Result<()> {
        // SAFETY: straightforward queries and drawing; every handle is released or owned by a Canvas.
        unsafe {
            let previous = GetForegroundWindow();
            let desktop = Rect::new(
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            );
            let (x, y, w, h) = (desktop.left, desktop.top, desktop.width(), desktop.height());
            // First of all the picture, so that open menus and tooltips are still in it.
            let shot = Canvas::new(w, h)?;
            let screen = GetDC(None);
            let copied = BitBlt(shot.dc, 0, 0, w, h, Some(screen), x, y, SRCCOPY);
            ReleaseDC(None, screen);
            copied?;

            let windows = visible_windows(&desktop);
            let monitors = monitors(&desktop);
            let mut overlay = Overlay::new(shot, windows, monitors, accent, mode)?;
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            overlay.point_at((p.x - x, p.y - y));
            overlay.draw(true);

            // Shown invisibly, painted, then revealed: there is never an empty or half-drawn frame.
            set_dwm_flag(self.window, DWMWA_CLOAK, true);
            let _ = SetWindowPos(self.window, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW);
            let dc = GetDC(Some(self.window));
            overlay.copy_to(dc, &overlay.bounds());
            ReleaseDC(Some(self.window), dc);
            set_dwm_flag(self.window, DWMWA_CLOAK, false);
            let _ = SetForegroundWindow(self.window);
            let _ = SetFocus(Some(self.window));
            self.pick = Some(Pick { overlay, reply, origin: (x, y), previous });
        }
        Ok(())
    }

    fn refresh(&mut self, everything: bool) {
        let Some(pick) = &mut self.pick else { return };
        let area = pick.overlay.draw(everything);
        // SAFETY: drawing on our own window from its own thread.
        unsafe {
            let dc = GetDC(Some(self.window));
            pick.overlay.copy_to(dc, &area);
            ReleaseDC(Some(self.window), dc);
        }
    }

    fn finish(&mut self, result: impl FnOnce(&Pick) -> Picked) {
        let Some(pick) = self.pick.take() else { return };
        let picked = result(&pick);
        // SAFETY: plain window calls. Focus goes back to where the user was.
        unsafe {
            let _ = ReleaseCapture();
            let _ = ShowWindow(self.window, SW_HIDE);
            let _ = SetForegroundWindow(pick.previous);
        }
        let _ = pick.reply.send(picked);
    }

    fn cancel(&mut self) {
        self.finish(|_| Picked::Cancelled);
    }

    fn take(&mut self, area: Rect) {
        let Some(pick) = &mut self.pick else { return };
        let on_desktop = area.offset(pick.origin.0, pick.origin.1);
        self.last = Some(on_desktop);
        let mode = pick.overlay.mode;
        if mode == Mode::Scroll {
            // The wheel works on the window that is in front.
            if let Some(w) = pick.overlay.subject(&area) {
                pick.previous = HWND(w.handle as *mut _);
            }
        }
        self.finish(|p| {
            let from = p.overlay.subject(&area).map(|w| Source {
                title: w.title.clone(),
                program: crate::program::name_of(HWND(w.handle as *mut _), &w.title),
                handle: w.handle,
            });
            if mode.is_live() {
                let window = p.overlay.clicked(&area).filter(|_| matches!(mode, Mode::Video | Mode::Gif));
                return Picked::Area { area: on_desktop, mode, from, window };
            }
            let (rgba, width, height) = p.overlay.crop(&area);
            Picked::Image { shot: Shot { rgba, width, height }, mode, from }
        });
    }

    /// Adds a part to those marked with Ctrl. `last`: it is the last one, so ask how to save them.
    fn mark(&mut self, area: Rect, last: bool) {
        let Some(pick) = &mut self.pick else { return };
        pick.overlay.release_drag();
        if area.width() > 2 && area.height() > 2 {
            pick.overlay.marked.push(area);
        }
        pick.overlay.choosing = last && !pick.overlay.marked.is_empty();
        // SAFETY: lets go of the pointer taken when the button went down.
        let _ = unsafe { ReleaseCapture() };
        self.refresh(true);
    }

    /// Captures every marked part at once.
    fn take_parts(&mut self, together: bool) {
        let Some(pick) = &self.pick else { return };
        let marked = pick.overlay.marked.clone();
        if marked.is_empty() {
            return;
        }
        self.last = marked.last().map(|a| a.offset(pick.origin.0, pick.origin.1));
        self.finish(|p| {
            let parts = marked
                .iter()
                .map(|area| {
                    let (rgba, width, height) = p.overlay.crop(area);
                    let from = p.overlay.subject(area).map(|w| Source {
                        title: w.title.clone(),
                        program: crate::program::name_of(HWND(w.handle as *mut _), &w.title),
                        handle: w.handle,
                    });
                    (Shot { rgba, width, height }, from)
                })
                .collect();
            Picked::Parts { parts, together }
        });
    }

    fn key_down(&mut self, key: VIRTUAL_KEY) {
        let last = self.last;
        let Some(pick) = &mut self.pick else { return };
        let o = &mut pick.overlay;
        if o.choosing {
            match key {
                VK_RETURN | VK_O | VK_1 => self.take_parts(true),
                VK_S | VK_2 => self.take_parts(false),
                VK_ESCAPE | VK_BACK => {
                    o.choosing = false;
                    self.refresh(true);
                }
                _ => {}
            }
            return;
        }
        if !o.marked.is_empty() {
            match key {
                VK_RETURN => {
                    o.choosing = true;
                    self.refresh(true);
                    return;
                }
                VK_BACK => {
                    o.marked.pop();
                    self.refresh(true);
                    return;
                }
                _ => {}
            }
        }
        match key {
            VK_ESCAPE => self.cancel(),
            VK_SPACE => o.moving = true,
            VK_RETURN if !o.measuring => {
                let area = o.selection();
                self.take(area);
            }
            // Print Screen again, if Windows passes it on: the whole screen, like the shortcut twice.
            VK_F | VK_SNAPSHOT => {
                let area = o.screen();
                self.take(area);
            }
            VK_A => {
                let area = o.bounds();
                self.take(area);
            }
            VK_R => {
                // The desktop may have changed since: keep the part that still exists.
                let area = last.map(|l| l.offset(-pick.origin.0, -pick.origin.1).intersect(&o.bounds()));
                if let Some(area) = area.filter(|a| !a.is_empty()) {
                    self.take(area);
                }
            }
            VK_D if !o.measuring => {
                let mode = o.mode;
                self.finish(|_| Picked::Timer(mode));
            }
            VK_B => {
                o.bar_low = !o.bar_low;
                self.refresh(true);
            }
            VK_P | VK_E | VK_T | VK_X | VK_S | VK_V | VK_G => {
                o.mode = match key {
                    VK_E => Mode::Edit,
                    VK_T => Mode::Text,
                    VK_X => Mode::Table,
                    VK_S => Mode::Scroll,
                    VK_V => Mode::Video,
                    VK_G => Mode::Gif,
                    _ => Mode::Image,
                };
                self.refresh(true);
            }
            VK_C if o.measuring => {
                if let Some(length) = o.length() {
                    self.finish(|_| Picked::Length(length));
                }
            }
            VK_C => self.finish(|p| Picked::Color(p.overlay.color())),
            VK_M => {
                let on = !o.measuring;
                o.measure(on);
                self.refresh(true);
            }
            VK_LEFT => nudge(-1, 0),
            VK_RIGHT => nudge(1, 0),
            VK_UP => nudge(0, -1),
            VK_DOWN => nudge(0, 1),
            _ => {}
        }
    }

    // ------------------------------------------------------------ card

    fn show_card(&mut self, card: Card) {
        if let Err(e) = self.try_show_card(card) {
            eprintln!("card failed: {}", e.message());
        }
    }

    fn try_show_card(&mut self, card: Card) -> Result<()> {
        // SAFETY: queries and drawing on our own window.
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let scale = monitor_scale(monitor);
            let px = |v: f32| (v * scale).round() as i32;
            let (w, h) = (px(340.0), px(92.0));
            let canvas = Canvas::new(w, h)?;
            canvas.fill(&canvas.bounds(), 0x1d2025);
            let mut left = px(16.0);
            if let Some(s) = &card.picture {
                let mut picture = Canvas::new(s.width as i32, s.height as i32)?;
                for (to, from) in picture.pixels_mut().iter_mut().zip(s.rgba.as_chunks::<4>().0) {
                    *to = u32::from_be_bytes([0, from[0], from[1], from[2]]);
                }
                let slot = Rect::new(px(10.0), px(10.0), px(108.0), h - px(20.0));
                canvas.fill(&slot, 0x101114);
                let (sw, sh) = (s.width as f32, s.height as f32);
                let fit = (slot.width() as f32 / sw).min(slot.height() as f32 / sh).min(scale);
                let (dw, dh) = (((sw * fit) as i32).max(1), ((sh * fit) as i32).max(1));
                let at = (slot.left + (slot.width() - dw) / 2, slot.top + (slot.height() - dh) / 2);
                SetStretchBltMode(canvas.dc, HALFTONE);
                let _ = StretchBlt(
                    canvas.dc, at.0, at.1, dw, dh, Some(picture.dc), 0, 0, picture.width, picture.height, SRCCOPY,
                );
                left = slot.right + px(14.0);
            }
            let (title, body) = (Font::new(px(14.0), true), Font::new(px(12.5), false));
            let area = Rect { left, top: px(18.0), right: w - px(12.0), bottom: px(38.0) };
            canvas.text(&card.title, &area, &title, 0xe8e9ec, DT_SINGLELINE | DT_END_ELLIPSIS);
            let area = Rect { top: px(40.0), bottom: h - px(14.0), ..area };
            canvas.text(&card.body, &area, &body, 0x9a9fab, DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL);

            let work = info.rcWork;
            self.shown = Some(CardView { canvas, opens: card.opens, alpha: 255 });
            let _ = SetLayeredWindowAttributes(self.card, Default::default(), 255, LWA_ALPHA);
            // Beside the pins in the corner, not over the newest one.
            let right = self.left_of_pins(&work.into()).map_or(work.right - px(16.0), |left| left - px(12.0));
            let (x, y) = (right - w, work.bottom - h - px(16.0));
            let _ = SetWindowPos(self.card, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE);
            let _ = InvalidateRect(Some(self.card), None, false);
            SetTimer(Some(self.card), TIMER, CARD_VISIBLE_MS, None);
        }
        Ok(())
    }

    fn hide_card(&mut self) {
        if self.shown.take().is_some() {
            // SAFETY: our own window and timer.
            unsafe {
                let _ = KillTimer(Some(self.card), TIMER);
                let _ = ShowWindow(self.card, SW_HIDE);
            }
            wait_for_screen();
        }
    }

    fn fade_card(&mut self) {
        let Some(view) = &mut self.shown else { return };
        if view.alpha <= FADE_STEP {
            return self.hide_card();
        }
        view.alpha -= FADE_STEP;
        // SAFETY: our own window; the shorter timer replaces the first one.
        unsafe {
            let _ = SetLayeredWindowAttributes(self.card, Default::default(), view.alpha, LWA_ALPHA);
            SetTimer(Some(self.card), TIMER, 16, None);
        }
    }

    /// The pointer is over the card: stay, and come back if it was fading.
    fn keep_card(&mut self) {
        let Some(view) = &mut self.shown else { return };
        view.alpha = 255;
        // SAFETY: as above.
        unsafe {
            let _ = SetLayeredWindowAttributes(self.card, Default::default(), 255, LWA_ALPHA);
            SetTimer(Some(self.card), TIMER, CARD_VISIBLE_MS, None);
        }
    }
}

/// Moves the pointer by single pixels, for exact edges. The resulting mouse message does the rest.
fn nudge(dx: i32, dy: i32) {
    let mut p = POINT::default();
    // SAFETY: plain pointer queries.
    unsafe {
        if GetCursorPos(&mut p).is_ok() {
            let _ = SetCursorPos(p.x + dx, p.y + dy);
        }
    }
}

fn point(l: LPARAM) -> (i32, i32) {
    (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32)
}

extern "system" fn overlay_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = match msg {
        WM_WORK => with_state(State::run_work),
        WM_MOUSEMOVE => with_state(|s| {
            if let Some(p) = &mut s.pick {
                const MK_SHIFT: usize = 0x0004; // in the mouse messages' key flags
                p.overlay.straight = w.0 & MK_SHIFT != 0;
                p.overlay.point_at(point(l));
                s.refresh(false);
            }
        }),
        WM_LBUTTONDOWN => with_state(|s| {
            if let Some(p) = s.pick.as_mut().filter(|p| p.overlay.choosing) {
                p.overlay.point_at(point(l));
                if let Some(together) = p.overlay.choice_at() {
                    s.take_parts(together);
                }
                return;
            }
            if let Some(p) = &mut s.pick {
                p.overlay.point_at(point(l));
                let bar_changed = p.overlay.press();
                if !bar_changed {
                    // SAFETY: our own window; keeps the drag when the pointer leaves it.
                    unsafe { SetCapture(window) };
                }
                s.refresh(bar_changed);
            }
        }),
        WM_LBUTTONUP => with_state(|s| {
            // A measurement stays on the screen; nothing is captured.
            if let Some(p) = s.pick.as_mut().filter(|p| p.overlay.measuring) {
                p.overlay.point_at(point(l));
                p.overlay.release_drag();
                // SAFETY: releases the capture taken when the button went down.
                let _ = unsafe { ReleaseCapture() };
                s.refresh(true);
                return;
            }
            let area = s.pick.as_mut().filter(|p| p.overlay.is_pressed()).map(|p| {
                p.overlay.point_at(point(l));
                p.overlay.selection()
            });
            let Some(area) = area else { return };
            // With Ctrl, the part is marked and more can follow. Without, the last one is added.
            // The message says which keys were down when the button went up.
            const MK_CONTROL: usize = 0x0008; // in the button messages' key flags
            let ctrl = w.0 & MK_CONTROL != 0;
            let marking = s.pick.as_ref().is_some_and(|p| p.overlay.mode == Mode::Image && (ctrl || !p.overlay.marked.is_empty()));
            if marking {
                s.mark(area, !ctrl);
            } else {
                s.take(area);
            }
        }),
        // During a drag the right button starts over, otherwise it cancels.
        WM_RBUTTONUP => with_state(|s| {
            if s.pick.as_mut().is_some_and(|p| p.overlay.release_drag()) {
                // SAFETY: releases the capture taken above.
                let _ = unsafe { ReleaseCapture() };
                s.refresh(true);
            } else {
                s.cancel();
            }
        }),
        // Alt may still be down from the shortcut, which turns key presses into "system" ones.
        // The shortcut's own letter may still be held, too: repeats only count for the arrows.
        WM_KEYDOWN | WM_SYSKEYDOWN => with_state(|s| {
            let key = VIRTUAL_KEY(w.0 as u16);
            let repeated = l.0 & 1 << 30 != 0;
            if !repeated || [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN].contains(&key) {
                s.key_down(key);
            }
        }),
        WM_KEYUP if w.0 == VK_SPACE.0 as usize => with_state(|s| {
            if let Some(p) = &mut s.pick {
                p.overlay.moving = false;
            }
        }),
        WM_SYSKEYUP | WM_SYSCHAR | WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            // SAFETY: begin and end are paired, as Windows requires even when nothing is drawn.
            unsafe {
                let dc = BeginPaint(window, &mut paint);
                with_state(|s| {
                    if let Some(p) = &s.pick {
                        p.overlay.copy_to(dc, &paint.rcPaint.into());
                    }
                });
                let _ = EndPaint(window, &paint);
            }
            return LRESULT(0);
        }
        // Another program came to the front. Posted, because this arrives inside our own calls too.
        WM_ACTIVATE if w.0 & 0xffff == 0 => {
            // SAFETY: posting to our own window.
            let _ = unsafe { PostMessageW(Some(window), WM_LOST_FOCUS, WPARAM(0), LPARAM(0)) };
            Some(())
        }
        // SAFETY: plain query. Ignored if we are in front again by now.
        WM_LOST_FOCUS if unsafe { GetForegroundWindow() } != window => with_state(State::cancel),
        _ => None,
    };
    match handled {
        Some(()) => LRESULT(0),
        // SAFETY: default handling with the arguments we were given.
        None => unsafe { DefWindowProcW(window, msg, w, l) },
    }
}

extern "system" fn card_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => drop(with_state(State::fade_card)),
        WM_MOUSEMOVE => drop(with_state(State::keep_card)),
        WM_LBUTTONUP | WM_RBUTTONUP => drop(with_state(|s| {
            let id = s.shown.as_ref().and_then(|c| c.opens);
            s.hide_card();
            if let (Some(id), WM_LBUTTONUP) = (id, msg) {
                (s.open)(id);
            }
        })),
        WM_PAINT => paint(window, |s, dc| {
            if let Some(c) = &s.shown {
                c.canvas.copy_to(dc, &c.canvas.bounds());
            }
        }),
        // SAFETY: default handling with the arguments we were given.
        _ => return unsafe { DefWindowProcW(window, msg, w, l) },
    }
    LRESULT(0)
}

extern "system" fn border_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_PAINT {
        paint(window, |s, dc| {
            if let Some((view, _)) = &s.hud {
                // SAFETY: the stock brush needs no cleanup; the region limits this to the border.
                unsafe {
                    SetDCBrushColor(dc, gdi::color(view.accent()));
                    let all = RECT { left: 0, top: 0, right: i16::MAX as i32, bottom: i16::MAX as i32 };
                    FillRect(dc, &all, HBRUSH(GetStockObject(DC_BRUSH).0));
                }
            }
        });
        return LRESULT(0);
    }
    // SAFETY: default handling with the arguments we were given.
    unsafe { DefWindowProcW(window, msg, w, l) }
}

extern "system" fn panel_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE | WM_MOUSELEAVE => drop(with_state(|s| {
            let Some((view, _)) = &mut s.hud else { return };
            let over = (msg == WM_MOUSEMOVE).then(|| view.button_at(point(l))).flatten();
            if over != view.hovered {
                view.hovered = over;
                view.draw();
                s.repaint_panel();
            }
            if msg == WM_MOUSELEAVE {
                // Asking again now would be answered at once, over and over, as the mouse is already gone.
                return;
            }
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: window,
                dwHoverTime: 0,
            };
            // SAFETY: the structure is complete; asks for one WM_MOUSELEAVE.
            let _ = unsafe { TrackMouseEvent(&mut track) };
        })),
        WM_LBUTTONUP => {
            let handled = with_state(|s| {
                let pressed = s.hud.as_ref().and_then(|(view, clicks)| Some((view.button_at(point(l))?, clicks)));
                let Some((button, clicks)) = pressed else { return };
                let _ = clicks.send(button);
                match button {
                    HudButton::Done => s.hud_saving(None),
                    HudButton::Cancel => s.hide_hud(),
                    HudButton::Undo => {}
                }
            });
            if handled.is_none() {
                // In the middle of something else. This press must not get lost.
                // SAFETY: posting to our own window.
                let _ = unsafe { PostMessageW(Some(window), msg, w, l) };
            }
        }
        WM_PAINT => paint(window, |s, dc| {
            if let Some((view, _)) = &s.hud {
                view.canvas().copy_to(dc, &view.canvas().bounds());
            }
        }),
        // SAFETY: default handling with the arguments we were given.
        _ => return unsafe { DefWindowProcW(window, msg, w, l) },
    }
    LRESULT(0)
}

fn paint(window: HWND, draw: impl FnOnce(&mut State, HDC)) {
    let mut paint = PAINTSTRUCT::default();
    // SAFETY: begin and end are paired, as Windows requires even when nothing is drawn.
    unsafe {
        let dc = BeginPaint(window, &mut paint);
        with_state(|s| draw(s, dc));
        let _ = EndPaint(window, &paint);
    }
}

// ---------------------------------------------------------------- looking around

/// The size of text on the screen at `point`, 1 for 100%.
pub fn scale_at(point: (i32, i32)) -> f32 {
    // SAFETY: plain query.
    monitor_scale(unsafe { MonitorFromPoint(POINT { x: point.0, y: point.1 }, MONITOR_DEFAULTTONEAREST) })
}

fn monitor_scale(monitor: HMONITOR) -> f32 {
    let (mut x, mut y) = (96, 96);
    // SAFETY: both outputs are valid; on failure they keep the default.
    let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) };
    x as f32 / 96.0
}

fn monitors(desktop: &Rect) -> Vec<Monitor> {
    extern "system" fn each(m: HMONITOR, _: HDC, r: *mut RECT, out: LPARAM) -> BOOL {
        // SAFETY: `out` is the vector below, which outlives the enumeration.
        unsafe { (*(out.0 as *mut Vec<(HMONITOR, RECT)>)).push((m, *r)) };
        true.into()
    }
    let mut found: Vec<(HMONITOR, RECT)> = Vec::new();
    // SAFETY: the callback runs only during this call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize)) };
    let mut list: Vec<Monitor> = found
        .into_iter()
        .map(|(m, r)| Monitor { area: Rect::from(r).offset(-desktop.left, -desktop.top), scale: monitor_scale(m) })
        .collect();
    if list.is_empty() {
        list.push(Monitor { area: Rect::new(0, 0, desktop.width(), desktop.height()), scale: 1.0 });
    }
    list
}

/// Visible top-level windows from front to back, relative to the desktop's corner.
fn visible_windows(desktop: &Rect) -> Vec<Window> {
    extern "system" fn each(window: HWND, out: LPARAM) -> BOOL {
        if let Some(area) = visible_bounds(window) {
            let mut title = [0u16; 512];
            // SAFETY: `out` is the vector below, which outlives the enumeration.
            unsafe {
                let n = GetWindowTextW(window, &mut title) as usize;
                let title = String::from_utf16_lossy(&title[..n]);
                (*(out.0 as *mut Vec<Window>)).push(Window { area, handle: window.0 as isize, title });
            }
        }
        true.into()
    }
    let mut found: Vec<Window> = Vec::new();
    // SAFETY: the callback runs only during this call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) };
    for w in &mut found {
        w.area = w.area.intersect(desktop).offset(-desktop.left, -desktop.top);
    }
    found.retain(|w| w.area.width() > 8 && w.area.height() > 8);
    found
}

fn visible_bounds(window: HWND) -> Option<Rect> {
    // SAFETY: queries only; outputs have the sizes the attributes require.
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        // Click-through layers, such as those of recording and game tools, cover the whole screen.
        if GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0 {
            return None;
        }
        let mut cloaked = 0u32; // suspended apps and windows on other virtual desktops
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        if cloaked != 0 {
            return None;
        }
        let mut name = [0u16; 32];
        let n = GetClassNameW(window, &mut name) as usize;
        let name = String::from_utf16_lossy(&name[..n]);
        if ["Progman", "WorkerW"].contains(&name.as_str()) {
            return None; // the desktop itself: the whole screen is meant then
        }
        if name.starts_with("ScreenVault") {
            return None; // our card and panel, which are not in the picture either
        }
        // Overlays of game and recording tools: in front of everything, across the whole screen, and empty.
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        let (mut alpha, mut flags) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS::default());
        let layered = style & WS_EX_LAYERED.0 != 0;
        let _ = GetLayeredWindowAttributes(window, None, Some(&mut alpha), Some(&mut flags));
        if layered && flags.contains(LWA_ALPHA) && alpha == 0 {
            return None;
        }
        let never_active = layered && style & WS_EX_NOACTIVATE.0 != 0;
        // Without the invisible border that resizable windows have.
        let mut r = RECT::default();
        DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32).ok()?;
        let area = Rect::from(r);
        if never_active {
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut info);
            let screen = Rect::from(info.rcMonitor);
            if area.intersect(&screen) == screen {
                return None;
            }
        }
        Some(area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Our own panel, not that of a ScreenVault that happens to run.
    fn own_window(class: &str) -> HWND {
        let class = Wide::new(class);
        let mut window = HWND::default();
        loop {
            // SAFETY: plain queries; an invalid handle ends the search.
            unsafe {
                window = FindWindowExW(None, Some(window), class.ptr(), None).expect("the window exists");
                let mut process = 0;
                GetWindowThreadProcessId(window, Some(&mut process));
                if process == std::process::id() {
                    return window;
                }
            }
        }
    }

    /// Painting and mouse clicks come last in a window's queue. If a window keeps sending itself
    /// messages, they never get their turn, and the panel is dead although everything else works.
    #[test]
    fn the_panel_still_answers_after_the_mouse_has_left_it() {
        let snipper = Snipper::start(|_| {}, || {}).unwrap();
        let (clicks, pressed) = channel();
        let buttons = vec![(HudButton::Done, "Stop and save"), (HudButton::Cancel, "Discard")];
        snipper.show_hud(Hud { area: Rect::new(60, 60, 200, 120), text: "Test".into(), buttons, accent: 0x7c8cff, border: true, microphone: false }, clicks);
        let panel = own_window("ScreenVaultPanel");
        let calm = |what: &str| {
            let start = Instant::now();
            // SAFETY: plain calls on our own window.
            unsafe {
                let _ = InvalidateRect(Some(panel), None, false);
                while GetUpdateRect(panel, None, false).as_bool() {
                    assert!(start.elapsed() < Duration::from_secs(2), "never painted again {what}");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        };
        std::thread::sleep(Duration::from_millis(150));
        calm("after it was shown");
        for _ in 0..3 {
            for (msg, at) in [(WM_MOUSEMOVE, 20 << 16 | 60), (WM_MOUSELEAVE, 0)] {
                // SAFETY: posting to our own window.
                unsafe { PostMessageW(Some(panel), msg, WPARAM(0), LPARAM(at)) }.unwrap();
            }
            std::thread::sleep(Duration::from_millis(60));
            calm("after the mouse has left");
        }
        // Somewhere on "Discard", at any scale: the last button ends just before the edge.
        let mut r = RECT::default();
        // SAFETY: as above.
        unsafe {
            GetWindowRect(panel, &mut r).unwrap();
            let at = ((r.bottom - r.top) / 2) << 16 | (r.right - r.left - 30);
            PostMessageW(Some(panel), WM_LBUTTONUP, WPARAM(0), LPARAM(at as isize)).unwrap();
        }
        assert_eq!(pressed.recv_timeout(Duration::from_secs(2)), Ok(HudButton::Cancel));
        snipper.hide_hud();
    }

    /// Drawing on the live screen: a stroke shows on the screen itself (so screenshots have it), its toolbar is
    /// kept out of screenshots, Space lets the mouse through, S asks for a screenshot and Esc ends it all.
    #[test]
    #[ignore = "draws over the screen for a moment"]
    fn drawing_on_the_screen() {
        use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        // SAFETY: plain call; fails harmlessly when the awareness is already set.
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let (shots, shot) = channel();
        let snipper = Snipper::start(|_| {}, move || {
            let _ = shots.send(());
        }).unwrap();
        snipper.ink(0x7c8cff);
        std::thread::sleep(Duration::from_millis(400));
        let (layer, bar) = (own_window("ScreenVaultInk"), own_window("ScreenVaultInkBar"));
        let at = |x: i32, y: i32| LPARAM(((y as u32) << 16 | x as u32 & 0xffff) as isize);
        let red = |x: i32, y: i32| {
            // SAFETY: the screen DC, released at once.
            unsafe {
                let dc = GetDC(None);
                let c = GetPixel(dc, x, y);
                ReleaseDC(None, dc);
                c.0 & 0xffffff == 0x303bff // 0xff3b30 as COLORREF
            }
        };
        let post = |msg: u32, w: usize, l: LPARAM| {
            // SAFETY: our own window.
            unsafe { PostMessageW(Some(layer), msg, WPARAM(w), l).unwrap() };
        };
        let key = |k: VIRTUAL_KEY| {
            post(WM_KEYDOWN, k.0 as usize, LPARAM(1));
            std::thread::sleep(Duration::from_millis(200));
        };
        // SAFETY: plain queries on our own windows.
        let transparent = || unsafe { GetWindowLongW(layer, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0 };
        let mut affinity = 0;
        // SAFETY: plain query on our own window.
        unsafe { GetWindowDisplayAffinity(bar, &mut affinity).unwrap() };
        assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0, "the toolbar is in screenshots");
        // SAFETY: plain query.
        let (x, y) = unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN)) };
        post(WM_LBUTTONDOWN, 1, at(300 - x, 500 - y));
        post(WM_MOUSEMOVE, 1, at(500 - x, 500 - y));
        post(WM_MOUSEMOVE, 1, at(700 - x, 500 - y));
        post(WM_LBUTTONUP, 0, at(700 - x, 500 - y));
        std::thread::sleep(Duration::from_millis(300));
        let drawn = red(500, 500);
        post(WM_RBUTTONUP, 0, at(10, 10)); // undo
        std::thread::sleep(Duration::from_millis(300));
        let undone = !red(500, 500);
        key(VK_SPACE);
        let through = transparent();
        key(VK_SPACE);
        let back = !transparent();
        // A laser line is there, then gone by itself.
        key(VK_L);
        post(WM_LBUTTONDOWN, 1, at(300 - x, 600 - y));
        post(WM_MOUSEMOVE, 1, at(700 - x, 600 - y));
        post(WM_LBUTTONUP, 0, at(700 - x, 600 - y));
        std::thread::sleep(Duration::from_millis(250));
        let laser = red(500, 600);
        std::thread::sleep(Duration::from_millis(1_400));
        let faded = !red(500, 600);
        // Zoom: a window over the screen, which Esc closes without ending the drawing.
        key(VK_Z);
        // SAFETY: plain queries.
        let zoomed = unsafe { IsWindowVisible(own_window("ScreenVaultInkZoom")).as_bool() };
        // SAFETY: our own window.
        unsafe { PostMessageW(Some(own_window("ScreenVaultInkZoom")), WM_KEYDOWN, WPARAM(VK_ESCAPE.0 as usize), LPARAM(1)).unwrap() };
        std::thread::sleep(Duration::from_millis(200));
        // SAFETY: plain query.
        let unzoomed = unsafe { IsWindow(Some(layer)).as_bool() } && {
            let class = Wide::new("ScreenVaultInkZoom");
            // SAFETY: plain query; our own process has no such window any more.
            let mut found = HWND::default();
            let mut any = false;
            while let Ok(w) = unsafe { FindWindowExW(None, Some(found), class.ptr(), None) } {
                let mut process = 0;
                // SAFETY: plain query.
                unsafe { GetWindowThreadProcessId(w, Some(&mut process)) };
                any |= process == std::process::id();
                found = w;
            }
            !any
        };
        assert_eq!((laser, faded, zoomed, unzoomed), (true, true, true, true));
        key(VK_P);
        key(VK_S);
        let asked = shot.recv_timeout(Duration::from_secs(1)).is_ok();
        key(VK_ESCAPE);
        // SAFETY: plain queries.
        let gone = unsafe { !IsWindow(Some(layer)).as_bool() && !IsWindow(Some(bar)).as_bool() };
        assert_eq!((drawn, undone, through, back, asked, gone), (true, true, true, true, true, true));
    }

    /// The timer shows its countdown at the top of the screen, then lets the capture go on.
    #[test]
    #[ignore = "shows the countdown on the screen for a moment"]
    fn the_timer_counts_down_then_lets_the_capture_go_on() {
        use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        // SAFETY: plain call; fails harmlessly when the awareness is already set.
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let snipper = Snipper::start(|_| {}, || {}).unwrap();
        let (sender, seen) = channel();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let window = own_window("ScreenVaultCountdown");
            // SAFETY: plain queries.
            let visible = unsafe { IsWindowVisible(window) }.as_bool();
            let _ = sender.send(visible);
        });
        let start = Instant::now();
        assert!(snipper.countdown(2, 0x7c8cff), "not cancelled");
        let waited = start.elapsed();
        assert!(waited >= Duration::from_millis(1_950) && waited < Duration::from_millis(2_400), "{waited:?}");
        assert!(seen.recv().unwrap(), "shown while counting");
        // Gone once it is over, so it is never in the capture.
        let gone = unsafe { FindWindowW(Wide::new("ScreenVaultCountdown").ptr(), None) };
        assert!(gone.is_err() || !unsafe { IsWindowVisible(gone.unwrap()) }.as_bool());
    }
}
