//! Screenshots pinned to the screen: small pictures that stay on top of everything until they are
//! closed. A click opens the screenshot in ScreenVault, dragging moves the pin, the mouse wheel makes
//! it larger or smaller, and its cross or a right click closes it. Pins that were not moved stack up
//! from the bottom right corner of their screen, the newest lowest. They are left out of screenshots
//! and recordings, like the panel shown while recording.

use super::gdi::{color, Canvas, Wide};
use super::geometry::Rect;
use super::{hud, monitor_scale, paint, with_state, Shot, State};
use windows::core::Result;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: &str = "ScreenVaultPin";
/// The size a pin starts at, at 96 dpi; it is never made larger than the picture itself.
const START: (f32, f32) = (280.0, 210.0);
const SMALLEST: f32 = 90.0;
const MARGIN: f32 = 16.0;
const GAP: f32 = 10.0;
const CLOSE: f32 = 22.0;
/// Pointer travel that turns a click into a drag.
const DRAG_START: i32 = 4;

/// A screenshot to pin; the picture is kept at most this large on its longest side.
pub struct Pin {
    pub id: i64,
    pub picture: Shot,
}
pub const LARGEST_PICTURE: u32 = 1_600;

pub(super) struct PinView {
    window: HWND,
    id: i64,
    picture: Canvas,
    canvas: Canvas,
    /// The work area of the screen it is on, and that screen's scale.
    work: Rect,
    scale: f32,
    /// Moved by the user: it stays where it was put.
    moved: bool,
    hover: bool,
    over_close: bool,
    /// Where the pointer and the pin were when the button went down, and whether it is a drag.
    press: Option<(POINT, Rect, bool)>,
}

impl PinView {
    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn close_button(&self) -> Rect {
        let (size, gap) = (self.px(CLOSE), self.px(6.0));
        Rect::new(self.canvas.width - size - gap, gap, size, size)
    }

    fn draw(&self) {
        let c = &self.canvas;
        self.picture.shrink_to(c);
        // A thin edge, so that a white picture does not melt into a white page.
        let b = c.bounds();
        for edge in [
            Rect { bottom: b.top + 1, ..b },
            Rect { top: b.bottom - 1, ..b },
            Rect { right: b.left + 1, ..b },
            Rect { left: b.right - 1, ..b },
        ] {
            c.fill(&edge, 0x4a4f5a);
        }
        if self.hover {
            let button = self.close_button();
            c.disc(&button, if self.over_close { 0xe5484d } else { 0x1d2025 });
            let arm = self.px(4.5);
            let (cx, cy) = ((button.left + button.right) / 2, (button.top + button.bottom) / 2);
            // SAFETY: a pen of our own, selected only for these lines and deleted afterwards.
            unsafe {
                let pen = CreatePen(PS_SOLID, self.px(1.6).max(1), color(0xffffff));
                let before = SelectObject(c.dc, pen.into());
                for (dx, dy) in [(arm, arm), (arm, -arm)] {
                    let _ = MoveToEx(c.dc, cx - dx, cy - dy, None);
                    let _ = LineTo(c.dc, cx + dx, cy + dy);
                }
                SelectObject(c.dc, before);
                let _ = DeleteObject(pen.into());
            }
        }
        // SAFETY: our own window.
        let _ = unsafe { InvalidateRect(Some(self.window), None, false) };
    }

    /// Gives the pin another size, keeping its picture's shape.
    fn resize(&mut self, long_side: i32) -> Result<()> {
        let (pw, ph) = (self.picture.width as f32, self.picture.height as f32);
        let most = (self.work.width() as f32 * 0.9 / pw).min(self.work.height() as f32 * 0.9 / ph);
        let least = SMALLEST * self.scale / pw.max(ph);
        let k = (long_side as f32 / pw.max(ph)).clamp(least.min(most), most);
        let (w, h) = (((pw * k).round() as i32).max(8), ((ph * k).round() as i32).max(8));
        self.canvas = Canvas::new(w, h)?;
        self.draw();
        Ok(())
    }

    fn area(&self) -> Rect {
        let mut r = RECT::default();
        // SAFETY: plain query on our own window.
        let _ = unsafe { GetWindowRect(self.window, &mut r) };
        r.into()
    }
}

pub(super) fn register() -> Result<()> {
    // SAFETY: plain class registration; the name outlives the call.
    unsafe {
        let class = Wide::new(CLASS);
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(pin_proc),
            hInstance: GetModuleHandleW(None)?.into(),
            hCursor: LoadCursorW(None, IDC_HAND)?,
            lpszClassName: class.ptr(),
            ..Default::default()
        });
    }
    Ok(())
}

impl State {
    pub(super) fn add_pin(&mut self, pin: Pin) {
        if let Err(e) = self.try_add_pin(pin) {
            eprintln!("pin failed: {}", e.message());
        }
    }

    fn try_add_pin(&mut self, pin: Pin) -> Result<()> {
        // SAFETY: queries, and a window of our own that `close_pin` destroys.
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let scale = monitor_scale(monitor);
            let s = &pin.picture;
            let mut picture = Canvas::new(s.width as i32, s.height as i32)?;
            for (to, from) in picture.pixels_mut().iter_mut().zip(s.rgba.as_chunks::<4>().0) {
                *to = u32::from_be_bytes([0, from[0], from[1], from[2]]);
            }
            let class = Wide::new(CLASS);
            let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let window = CreateWindowExW(
                ex,
                class.ptr(),
                class.ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            let round = DWMWCP_ROUNDSMALL;
            let _ = DwmSetWindowAttribute(
                window,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const round).cast(),
                size_of_val(&round) as u32,
            );
            hud::hide_from_captures(window);
            let mut view = PinView {
                window,
                id: pin.id,
                picture,
                canvas: Canvas::new(1, 1)?,
                work: info.rcWork.into(),
                scale,
                moved: false,
                hover: false,
                over_close: false,
                press: None,
            };
            // As large as fits the starting box, but never larger than the picture.
            let fit = (START.0 * scale / s.width as f32).min(START.1 * scale / s.height as f32).min(1.0);
            view.resize(((s.width.max(s.height) as f32) * fit).round() as i32)?;
            self.pins.push(view);
        }
        self.stack_pins();
        Ok(())
    }

    /// Puts the pins that were not moved in a column in the bottom right corner, newest lowest. Those
    /// that no longer fit are closed.
    fn stack_pins(&mut self) {
        let mut tops: Vec<(Rect, i32)> = Vec::new(); // bottom of the next pin on each screen
        let mut gone = Vec::new();
        for view in self.pins.iter().rev().filter(|v| !v.moved) {
            let at = match tops.iter_mut().find(|t| t.0 == view.work) {
                Some(t) => t,
                None => {
                    tops.push((view.work, view.work.bottom - view.px(MARGIN)));
                    tops.last_mut().unwrap()
                }
            };
            let (w, h) = (view.canvas.width, view.canvas.height);
            let top = at.1 - h;
            if top < view.work.top + view.px(MARGIN) && at.1 != view.work.bottom - view.px(MARGIN) {
                gone.push(view.window);
                continue;
            }
            let left = view.work.right - view.px(MARGIN) - w;
            // SAFETY: our own window.
            let _ = unsafe { SetWindowPos(view.window, Some(HWND_TOPMOST), left, top, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE) };
            at.1 = top - view.px(GAP);
        }
        for window in gone {
            self.close_pin(window);
        }
    }

    pub(super) fn close_pin(&mut self, window: HWND) {
        if let Some(i) = self.pins.iter().position(|v| v.window == window) {
            let view = self.pins.remove(i);
            // SAFETY: our own window, gone from the list first so that nothing uses it afterwards.
            let _ = unsafe { DestroyWindow(view.window) };
            if !view.moved {
                self.stack_pins();
            }
        }
    }

    /// Where the card should end on the right, to leave the pins in the corner visible.
    pub(super) fn left_of_pins(&self, work: &Rect) -> Option<i32> {
        self.pins.iter().filter(|v| !v.moved && v.work == *work).map(|v| v.area().left).min()
    }

    fn pin(&mut self, window: HWND) -> Option<&mut PinView> {
        self.pins.iter_mut().find(|v| v.window == window)
    }
}

fn point(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32)
}

fn cursor() -> POINT {
    let mut p = POINT::default();
    // SAFETY: plain query.
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

extern "system" fn pin_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = match msg {
        // Clicking a pin leaves the program in front where it is.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => with_state(|s| {
            let Some(view) = s.pin(window) else { return };
            if let Some((from, area, dragging)) = &mut view.press {
                let p = cursor();
                let (dx, dy) = (p.x - from.x, p.y - from.y);
                *dragging |= dx.abs().max(dy.abs()) >= DRAG_START;
                if *dragging {
                    // SAFETY: our own window.
                    let _ = unsafe {
                        SetWindowPos(window, None, area.left + dx, area.top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)
                    };
                }
                return;
            }
            let over_close = view.close_button().contains(point(l));
            if !view.hover || over_close != view.over_close {
                if !view.hover {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    };
                    // SAFETY: the structure is filled in as Windows requires.
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                (view.hover, view.over_close) = (true, over_close);
                view.draw();
            }
        }),
        WM_MOUSELEAVE => with_state(|s| {
            if let Some(view) = s.pin(window) {
                (view.hover, view.over_close) = (false, false);
                view.draw();
            }
        }),
        WM_LBUTTONDOWN => with_state(|s| {
            if let Some(view) = s.pin(window) {
                view.press = Some((cursor(), view.area(), false));
                // SAFETY: our own window; keeps the drag when the pointer leaves it.
                unsafe { SetCapture(window) };
            }
        }),
        WM_LBUTTONUP => with_state(|s| {
            let Some(view) = s.pin(window) else { return };
            let Some((_, _, dragging)) = view.press.take() else { return };
            // SAFETY: lets go of the pointer taken when the button went down.
            let _ = unsafe { ReleaseCapture() };
            if dragging {
                if !view.moved {
                    view.moved = true;
                    s.stack_pins();
                }
                return;
            }
            let (id, close) = (view.id, view.close_button().contains(point(l)));
            s.close_pin(window);
            if !close {
                (s.open)(id);
            }
        }),
        WM_RBUTTONUP => with_state(|s| s.close_pin(window)),
        WM_MOUSEWHEEL => with_state(|s| {
            let Some(view) = s.pin(window) else { return };
            let notches = (w.0 >> 16 & 0xffff) as i16 as f32 / WHEEL_DELTA as f32;
            let before = view.area();
            let long = view.canvas.width.max(view.canvas.height) as f32 * 1.15f32.powf(notches);
            if view.resize(long.round() as i32).is_err() {
                return;
            }
            let (w, h) = (view.canvas.width, view.canvas.height);
            if view.moved {
                // Larger or smaller around its middle.
                let (cx, cy) = ((before.left + before.right) / 2, (before.top + before.bottom) / 2);
                // SAFETY: our own window.
                let _ = unsafe { SetWindowPos(window, None, cx - w / 2, cy - h / 2, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
            } else {
                s.stack_pins();
            }
        }),
        WM_PAINT => {
            paint(window, |s, dc| {
                if let Some(view) = s.pin(window) {
                    view.canvas.copy_to(dc, &view.canvas.bounds());
                }
            });
            Some(())
        }
        WM_ERASEBKGND => return LRESULT(1),
        _ => None,
    };
    match handled {
        Some(()) => LRESULT(0),
        // SAFETY: default handling with the arguments we were given.
        None => unsafe { DefWindowProcW(window, msg, w, l) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(hover: bool, over_close: bool) -> PinView {
        let mut picture = Canvas::new(400, 200).unwrap();
        picture.pixels_mut().iter_mut().for_each(|p| *p = 0x3366cc);
        let mut v = PinView {
            window: HWND::default(),
            id: 1,
            picture,
            canvas: Canvas::new(1, 1).unwrap(),
            work: Rect::new(0, 0, 1920, 1040),
            scale: 1.0,
            moved: false,
            hover,
            over_close,
            press: None,
        };
        v.resize(280).unwrap();
        v
    }

    #[test]
    fn a_pin_shows_its_picture_with_an_edge_and_a_cross_on_hover() {
        let v = view(false, false);
        assert_eq!((v.canvas.width, v.canvas.height), (280, 140), "the picture's shape is kept");
        assert_eq!(v.canvas.pixel((140, 70)), 0x3366cc, "the picture fills it");
        assert_eq!(v.canvas.pixel((0, 70)), 0x4a4f5a, "a thin edge");
        let b = v.close_button();
        let middle = ((b.left + b.right) / 2, (b.top + b.bottom) / 2);
        assert_eq!(v.canvas.pixel((b.left + 3, middle.1)), 0x3366cc, "no cross without the pointer");
        let v = view(true, false);
        assert_eq!(v.canvas.pixel((b.left + 3, middle.1)), 0x1d2025, "a dark round button");
        assert_eq!(v.canvas.pixel(middle), 0xffffff, "with a white cross");
        let v = view(true, true);
        assert_eq!(v.canvas.pixel((b.left + 3, middle.1)), 0xe5484d, "red under the pointer");
    }

    #[test]
    fn the_mouse_wheel_size_stays_within_the_screen() {
        let mut v = view(false, false);
        v.resize(100_000).unwrap();
        assert!(v.canvas.width <= 1920 * 9 / 10 && v.canvas.height <= 1040 * 9 / 10);
        v.resize(1).unwrap();
        assert_eq!(v.canvas.width.max(v.canvas.height), SMALLEST as i32);
    }
}
