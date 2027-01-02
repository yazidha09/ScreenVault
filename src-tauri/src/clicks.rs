//! Clicks and keyboard shortcuts, drawn into recordings so that whoever watches sees what was done.
//!
//! Only shortcuts are shown: a key together with Ctrl, Alt or the Windows key, or a key that types nothing,
//! such as Enter or an arrow. What is typed, a password for one, never appears. Nothing is drawn on the
//! screen itself, only in the recording.

use crate::snip::{Canvas, Font, Rect};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::Graphics::Gdi::{DT_CENTER, DT_SINGLELINE, DT_VCENTER};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

/// How often the mouse and keyboard are looked at: shorter than the quickest click.
const POLL: Duration = Duration::from_millis(8);
/// A click's ring grows and fades for this long after the button is let go.
const RIPPLE: Duration = Duration::from_millis(450);
/// A shortcut stays this long, the last part fading.
const SHORTCUT: Duration = Duration::from_millis(1_600);
const FADE: Duration = Duration::from_millis(350);
const LEFT: u32 = 0xffd60a;
const RIGHT: u32 = 0x4ea1ff;

#[derive(Clone, Copy, Debug)]
struct Click {
    /// Desktop coordinates.
    at: (i32, i32),
    right: bool,
    /// When the button was let go.
    up: Option<Instant>,
}

#[derive(Default)]
struct Seen {
    clicks: Vec<Click>,
    shortcut: Option<(String, Instant)>,
}

/// Watches the mouse buttons and the keyboard while a recording runs.
pub struct Watcher {
    seen: Arc<Mutex<Seen>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    font: Font,
    scale: f32,
}

fn held(key: VIRTUAL_KEY) -> bool {
    // SAFETY: plain query.
    unsafe { GetAsyncKeyState(key.0 as i32) as u16 & 0x8000 != 0 }
}

impl Watcher {
    /// `clicks` and `keys` say what to watch; `scale` is the size of the screen's text, 1 for 100%.
    pub fn start(clicks: bool, keys: bool, scale: f32) -> Self {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = (clicks || keys).then(|| {
            let (seen, stop) = (seen.clone(), stop.clone());
            std::thread::spawn(move || watch(&seen, &stop, clicks, keys))
        });
        Self { seen, stop, thread, font: Font::new((20.0 * scale) as i32, true), scale }
    }

    /// As if the mouse had clicked at `at` (still held) and `shortcut` had been pressed, for tests.
    #[cfg(test)]
    pub fn pretend(&self, at: (i32, i32), shortcut: &str) {
        let mut seen = self.seen.lock().unwrap();
        seen.clicks.push(Click { at, right: false, up: None });
        seen.shortcut = Some((shortcut.into(), Instant::now()));
    }

    /// Whether something is shown, so that every picture differs from the one before.
    pub fn moving(&self) -> bool {
        let seen = self.seen.lock().unwrap();
        !seen.clicks.is_empty() || seen.shortcut.as_ref().is_some_and(|(_, at)| at.elapsed() < SHORTCUT)
    }

    /// Draws what is to be seen `now` over a picture of `area`.
    pub fn draw(&self, canvas: &mut Canvas, area: &Rect, now: Instant) {
        let (clicks, shortcut) = {
            let mut seen = self.seen.lock().unwrap();
            seen.clicks.retain(|c| c.up.is_none_or(|up| now.saturating_duration_since(up) < RIPPLE));
            (seen.clicks.clone(), seen.shortcut.clone())
        };
        let s = self.scale;
        let (w, h) = (canvas.width, canvas.height);
        for c in clicks {
            let (x, y) = ((c.at.0 - area.left) as f32, (c.at.1 - area.top) as f32);
            let color = if c.right { RIGHT } else { LEFT };
            match c.up {
                None => {
                    ring(canvas.pixels_mut(), w, h, (x, y), 15.0 * s, None, color, 0.35);
                    ring(canvas.pixels_mut(), w, h, (x, y), 15.0 * s, Some(2.5 * s), color, 0.95);
                }
                Some(up) => {
                    let t = now.saturating_duration_since(up).as_secs_f32() / RIPPLE.as_secs_f32();
                    let radius = (15.0 + 17.0 * t) * s;
                    ring(canvas.pixels_mut(), w, h, (x, y), radius, Some(2.5 * s), color, 0.95 * (1.0 - t));
                }
            }
        }
        if let Some((text, at)) = shortcut {
            let age = now.saturating_duration_since(at);
            if age < SHORTCUT {
                let fade = (SHORTCUT - age).as_secs_f32() / FADE.as_secs_f32();
                let width = canvas.text_width(&text, &self.font) as f32 + 36.0 * s;
                let height = 44.0 * s;
                let (cx, cy) = (w as f32 / 2.0, h as f32 - height / 2.0 - 28.0 * s);
                let pill = (cx - width / 2.0, cy - height / 2.0, width, height);
                rounded(canvas.pixels_mut(), w, h, pill, 12.0 * s, 0x16181c, 0.88 * fade.min(1.0));
                // Text cannot fade: it goes with the last moment of its background.
                if fade > 0.35 {
                    let area = Rect::new(pill.0 as i32, pill.1 as i32, pill.2 as i32, pill.3 as i32);
                    canvas.text(&text, &area, &self.font, 0xffffff, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                }
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn watch(seen: &Mutex<Seen>, stop: &AtomicBool, clicks: bool, keys: bool) {
    let mut buttons = [held(VK_LBUTTON), held(VK_RBUTTON)];
    let mut down = [false; 256];
    for (k, d) in down.iter_mut().enumerate() {
        *d = held(VIRTUAL_KEY(k as u16)); // what is held already, such as the recording's own shortcut, is not new
    }
    while !stop.load(Relaxed) {
        let now = Instant::now();
        if clicks {
            for (i, key) in [VK_LBUTTON, VK_RBUTTON].into_iter().enumerate() {
                let pressed = held(key);
                if pressed != buttons[i] {
                    buttons[i] = pressed;
                    let mut seen = seen.lock().unwrap();
                    if pressed {
                        let mut p = POINT::default();
                        // SAFETY: plain query.
                        let _ = unsafe { GetCursorPos(&mut p) };
                        seen.clicks.push(Click { at: (p.x, p.y), right: i == 1, up: None });
                    } else if let Some(c) = seen.clicks.iter_mut().rev().find(|c| c.right == (i == 1) && c.up.is_none()) {
                        c.up = Some(now);
                    }
                }
            }
        }
        if keys {
            for k in 8..=254u16 {
                let key = VIRTUAL_KEY(k);
                if is_modifier(key) || [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2].contains(&key) {
                    continue;
                }
                let pressed = held(key);
                if pressed && !down[k as usize] {
                    if let Some(text) = shortcut(key, held(VK_CONTROL), held(VK_MENU), held(VK_SHIFT), held(VK_LWIN) || held(VK_RWIN)) {
                        seen.lock().unwrap().shortcut = Some((text, now));
                    }
                }
                down[k as usize] = pressed;
            }
        }
        std::thread::sleep(POLL);
    }
}

fn is_modifier(key: VIRTUAL_KEY) -> bool {
    [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LSHIFT, VK_RSHIFT, VK_LCONTROL, VK_RCONTROL, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN]
        .contains(&key)
}

/// What to show for `key` pressed with these modifiers; `None` for typing.
pub fn shortcut(key: VIRTUAL_KEY, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<String> {
    let special = special_name(key);
    if special.is_none() && !(ctrl || alt || win) {
        return None; // a letter, a digit or a sign: typing
    }
    // Ctrl+Alt is AltGr on many keyboards, which types signs such as @ or €.
    if ctrl && alt && !win && special.is_none() {
        return None;
    }
    let name = match special {
        Some(name) => name.to_owned(),
        None => typed_name(key)?,
    };
    let mut parts: Vec<&str> = Vec::new();
    if win {
        parts.push("Win");
    }
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    parts.push(&name);
    Some(parts.join(" + "))
}

/// Keys that type nothing, by name.
fn special_name(key: VIRTUAL_KEY) -> Option<&'static str> {
    Some(match key {
        VK_RETURN => "Enter",
        VK_ESCAPE => "Esc",
        VK_TAB => "Tab",
        VK_BACK => "Backspace",
        VK_DELETE => "Delete",
        VK_INSERT => "Insert",
        VK_HOME => "Home",
        VK_END => "End",
        VK_PRIOR => "Page Up",
        VK_NEXT => "Page Down",
        VK_LEFT => "←",
        VK_UP => "↑",
        VK_RIGHT => "→",
        VK_DOWN => "↓",
        VK_SNAPSHOT => "Print Screen",
        VK_F1 => "F1",
        VK_F2 => "F2",
        VK_F3 => "F3",
        VK_F4 => "F4",
        VK_F5 => "F5",
        VK_F6 => "F6",
        VK_F7 => "F7",
        VK_F8 => "F8",
        VK_F9 => "F9",
        VK_F10 => "F10",
        VK_F11 => "F11",
        VK_F12 => "F12",
        _ => return None,
    })
}

/// The sign a key types, as the keyboard layout says: A on every layout, Z where it is Z.
fn typed_name(key: VIRTUAL_KEY) -> Option<String> {
    if key == VK_SPACE {
        return Some("Space".into());
    }
    // SAFETY: plain query.
    let c = unsafe { MapVirtualKeyW(key.0 as u32, MAPVK_VK_TO_CHAR) } & 0xffff;
    char::from_u32(c).filter(|c| !c.is_control() && *c != '\0').map(|c| c.to_uppercase().collect())
}

/// Draws a ring (or a disc, without `thickness`) over pixels, `opacity` from 0 to 1, smooth at its edges.
#[allow(clippy::too_many_arguments)]
pub fn ring(pixels: &mut [u32], w: i32, h: i32, (cx, cy): (f32, f32), radius: f32, thickness: Option<f32>, color: u32, opacity: f32) {
    let reach = radius + 2.0;
    let (left, right) = (((cx - reach).floor() as i32).max(0), ((cx + reach).ceil() as i32).min(w));
    let (top, bottom) = (((cy - reach).floor() as i32).max(0), ((cy + reach).ceil() as i32).min(h));
    for y in top..bottom {
        for x in left..right {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let outside = (radius + 0.5 - d).clamp(0.0, 1.0);
            let inside = thickness.map_or(1.0, |t| (d - (radius - t) + 0.5).clamp(0.0, 1.0));
            blend(&mut pixels[(y * w + x) as usize], color, outside * inside * opacity);
        }
    }
}

/// A rectangle with round corners: `(left, top, width, height)`.
pub fn rounded(pixels: &mut [u32], w: i32, h: i32, (l, t, rw, rh): (f32, f32, f32, f32), radius: f32, color: u32, opacity: f32) {
    let (cx, cy, hx, hy) = (l + rw / 2.0, t + rh / 2.0, rw / 2.0 - radius, rh / 2.0 - radius);
    for y in (t.floor() as i32).max(0)..((t + rh).ceil() as i32).min(h) {
        for x in (l.floor() as i32).max(0)..((l + rw).ceil() as i32).min(w) {
            let (dx, dy) = (((x as f32 + 0.5 - cx).abs() - hx).max(0.0), ((y as f32 + 0.5 - cy).abs() - hy).max(0.0));
            let d = (dx * dx + dy * dy).sqrt() - radius;
            blend(&mut pixels[(y * w + x) as usize], color, (0.5 - d).clamp(0.0, 1.0) * opacity);
        }
    }
}

fn blend(pixel: &mut u32, color: u32, alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let dst = *pixel;
    let mix = |shift: u32| {
        let (a, b) = ((color >> shift & 255) as f32, (dst >> shift & 255) as f32);
        ((a * alpha + b * (1.0 - alpha)).round() as u32).min(255) << shift
    };
    *pixel = 0xff00_0000 | mix(16) | mix(8) | mix(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shortcuts_are_shown_never_what_is_typed() {
        let k = |c: char| VIRTUAL_KEY(c as u16);
        assert_eq!(shortcut(k('C'), true, false, false, false).as_deref(), Some("Ctrl + C"));
        assert_eq!(shortcut(k('S'), true, false, true, false).as_deref(), Some("Ctrl + Shift + S"));
        assert_eq!(shortcut(k('D'), false, false, false, true).as_deref(), Some("Win + D"));
        assert_eq!(shortcut(VK_TAB, false, true, false, false).as_deref(), Some("Alt + Tab"));
        assert_eq!(shortcut(VK_RETURN, false, false, false, false).as_deref(), Some("Enter"));
        assert_eq!(shortcut(VK_LEFT, false, false, true, false).as_deref(), Some("Shift + ←"));
        assert_eq!(shortcut(k('A'), false, false, false, false), None, "a letter is typing");
        assert_eq!(shortcut(k('A'), false, false, true, false), None, "so is a capital");
        assert_eq!(shortcut(k('7'), false, false, false, false), None, "and a digit");
        assert_eq!(shortcut(VK_SPACE, false, false, false, false), None, "and a space");
        assert_eq!(shortcut(k('E'), true, true, false, false), None, "AltGr types signs such as €");
    }

    #[test]
    fn rings_and_pills_are_drawn_softly() {
        let (w, h) = (60, 40);
        let mut p = vec![0xff00_0000u32; (w * h) as usize];
        ring(&mut p, w, h, (30.0, 20.0), 10.0, Some(2.0), 0xffffff, 1.0);
        assert_eq!(p[(20 * w + 30) as usize], 0xff00_0000, "a ring is empty in its middle");
        assert_eq!(p[(20 * w + 38) as usize] & 0xffffff, 0xffffff, "and solid on its edge");
        let edge = p[(20 * w + 41) as usize] & 255;
        assert!(edge < 255, "soft outside: {edge}");
        let mut q = vec![0xff00_0000u32; (w * h) as usize];
        rounded(&mut q, w, h, (10.0, 10.0, 40.0, 20.0), 6.0, 0xffffff, 0.5);
        assert_eq!(q[(20 * w + 30) as usize] & 255, 128, "half see-through");
        assert_eq!(q[(10 * w + 10) as usize] & 255, 0, "round corners");
    }
}
