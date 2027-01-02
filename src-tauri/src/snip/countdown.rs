//! The timer: a small panel at the top of the screen that counts down before the capture screen opens.
//! Clicks go through it, so menus can be opened meanwhile, and it is never in a picture.

use super::gdi::{Canvas, Font, Wide};
use super::geometry::Rect;
use super::{hud, monitor_scale, overlay::on_accent, paint, set_dwm_flag, wait_for_screen, with_state, State};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "ScreenVaultCountdown";
const TICK: usize = 1;
const PANEL: u32 = 0x16181c;

pub(super) struct Countdown {
    window: HWND,
    canvas: Canvas,
    ends: Instant,
    /// The number of seconds shown.
    shown: u64,
    scale: f32,
    accent: u32,
    reply: Sender<bool>,
}

pub(super) fn register() -> Result<()> {
    // SAFETY: plain class registration; the name outlives the call.
    unsafe {
        let class = Wide::new(CLASS);
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(countdown_proc),
            hInstance: GetModuleHandleW(None)?.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class.ptr(),
            ..Default::default()
        });
    }
    Ok(())
}

/// Whole seconds left, rounded up: 3, 2, 1.
fn seconds_left(ends: Instant, now: Instant) -> u64 {
    let left = ends.saturating_duration_since(now);
    left.as_millis().div_ceil(1000) as u64
}

impl Countdown {
    fn start(seconds: u32, accent: u32, reply: Sender<bool>) -> Result<Self> {
        // SAFETY: a window of our own, destroyed in `Drop`; plain queries.
        unsafe {
            let class = Wide::new(CLASS);
            let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
            let instance = GetModuleHandleW(None)?.into();
            let window = CreateWindowExW(ex, class.ptr(), class.ptr(), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None)?;
            SetLayeredWindowAttributes(window, Default::default(), 245, LWA_ALPHA)?;
            set_dwm_flag(window, DWMWA_TRANSITIONS_FORCEDISABLED, true);
            hud::hide_from_captures(window);
            let round = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), size_of_val(&round) as u32);

            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let scale = monitor_scale(monitor);
            let px = |v: f32| (v * scale).round() as i32;
            let (w, h) = (px(360.0), px(68.0));
            let work = Rect::from(info.rcWork);
            let (x, y) = (work.left + (work.width() - w) / 2, work.top + px(24.0));

            let ends = Instant::now() + Duration::from_secs(seconds as u64);
            let countdown = Self {
                window,
                canvas: Canvas::new(w, h)?,
                ends,
                shown: seconds as u64,
                scale,
                accent,
                reply,
            };
            countdown.draw();
            let _ = SetWindowPos(window, Some(HWND_TOPMOST), x, y, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE);
            SetTimer(Some(window), TICK, 40, None);
            Ok(countdown)
        }
    }

    fn draw(&self) {
        let px = |v: f32| (v * self.scale).round() as i32;
        let c = &self.canvas;
        c.fill(&c.bounds(), PANEL);
        let disc = Rect::new(px(14.0), px(12.0), px(44.0), px(44.0));
        c.disc(&disc, self.accent);
        let number = Font::new(px(22.0), true);
        c.text(&self.shown.to_string(), &disc, &number, on_accent(self.accent), DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        let left = disc.right + px(14.0);
        let right = c.width - px(14.0);
        let (title, body) = (Font::new(px(14.0), true), Font::new(px(12.5), false));
        let line = Rect { left, right, top: px(14.0), bottom: px(34.0) };
        c.text("Get ready to capture", &line, &title, 0xe8e9ec, DT_SINGLELINE | DT_END_ELLIPSIS);
        let line = Rect { top: px(35.0), bottom: px(56.0), ..line };
        c.text("Open the menu or window you want. Esc cancels.", &line, &body, 0x9a9fab, DT_SINGLELINE | DT_END_ELLIPSIS);
    }
}

impl Drop for Countdown {
    fn drop(&mut self) {
        // SAFETY: our own window and timer.
        unsafe {
            let _ = KillTimer(Some(self.window), TICK);
            let _ = DestroyWindow(self.window);
        }
    }
}

impl State {
    /// Counts down `seconds`, then answers true; false if Esc was pressed.
    pub(super) fn start_countdown(&mut self, seconds: u32, accent: u32, reply: Sender<bool>) {
        if self.countdown.is_some() {
            let _ = reply.send(false);
            return;
        }
        match Countdown::start(seconds.max(1), accent, reply.clone()) {
            Ok(c) => self.countdown = Some(c),
            Err(e) => {
                eprintln!("countdown failed: {}", e.message());
                let _ = reply.send(true); // capture at once rather than not at all
            }
        }
    }

    fn tick_countdown(&mut self) {
        let Some(c) = &mut self.countdown else { return };
        // SAFETY: plain query. The high bit is set while the key is down.
        let escape = unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } as u16 & 0x8000 != 0;
        let left = seconds_left(c.ends, Instant::now());
        if escape || left == 0 {
            let c = self.countdown.take().expect("checked above");
            let reply = c.reply.clone();
            drop(c);
            wait_for_screen(); // gone before the screen is copied
            let _ = reply.send(!escape);
            return;
        }
        // Other windows that stay on top, clicked meanwhile, must not hide it.
        // SAFETY: our own window; neither moved nor activated.
        let _ = unsafe { SetWindowPos(c.window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        if left != c.shown {
            c.shown = left;
            c.draw();
            // SAFETY: our own window.
            let _ = unsafe { InvalidateRect(Some(c.window), None, false) };
        }
    }
}

extern "system" fn countdown_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => drop(with_state(State::tick_countdown)),
        WM_PAINT => paint(window, |s, dc| {
            if let Some(c) = &s.countdown {
                c.canvas.copy_to(dc, &c.canvas.bounds());
            }
        }),
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        // SAFETY: default handling with the arguments we were given.
        _ => return unsafe { DefWindowProcW(window, msg, w, l) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_counts_whole_seconds_down_to_one() {
        let start = Instant::now();
        let ends = start + Duration::from_secs(3);
        assert_eq!(seconds_left(ends, start), 3);
        assert_eq!(seconds_left(ends, start + Duration::from_millis(1)), 3);
        assert_eq!(seconds_left(ends, start + Duration::from_millis(1_000)), 2);
        assert_eq!(seconds_left(ends, start + Duration::from_millis(2_999)), 1);
        assert_eq!(seconds_left(ends, ends), 0);
        assert_eq!(seconds_left(ends, ends + Duration::from_secs(1)), 0);
    }
}
