//! What is on screen while something is being recorded or scrolled: a border around the area and a
//! small panel with the progress and buttons. Neither appears in the recording.

use super::gdi::{Canvas, Font};
use super::geometry::Rect;
use super::HudButton;
use windows::core::Result;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const BORDER: f32 = 3.0;
/// The longest text that is shown; the panel keeps its size while the text changes.
const LONGEST: &str = "Recording 29:59 of 30:00";

pub struct Hud {
    /// Desktop coordinates.
    pub area: Rect,
    pub text: String,
    pub buttons: Vec<(HudButton, &'static str)>,
    pub accent: u32,
    /// A border around the area. Left out where it would be in the way or follows something else.
    pub border: bool,
}

pub struct HudView {
    hud: Hud,
    canvas: Canvas,
    scale: f32,
    fonts: (Font, Font),
    buttons: Vec<(HudButton, Rect)>,
    pub hovered: Option<HudButton>,
    saving: bool,
}

/// Keeps a window out of every screen capture, ours included.
pub fn hide_from_captures(window: HWND) {
    // SAFETY: our own window. Windows before 2004 refuse, and it then simply is in the picture.
    let _ = unsafe { SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) };
}

impl HudView {
    /// Shows the border and the panel. `screen` is the monitor around the area.
    pub fn show(hud: Hud, border: HWND, panel: HWND, screen: &Rect, scale: f32) -> Result<Self> {
        let px = |v: f32| (v * scale).round() as i32;
        let fonts = (Font::new(px(13.5), true), Font::new(px(13.0), true));
        let probe = Canvas::new(1, 1)?;
        let mut buttons = Vec::new();
        let mut x = px(50.0) + probe.text_width(LONGEST, &fonts.0);
        for (id, name) in &hud.buttons {
            let width = probe.text_width(name, &fonts.1) + px(26.0);
            buttons.push((*id, Rect::new(x, px(8.0), width, px(30.0))));
            x += width + px(6.0);
        }
        let (w, h) = (x + px(4.0), px(46.0));
        let a = hud.area;
        let gap = px(10.0);
        let left = (a.left + (a.width() - w) / 2).clamp(screen.left, (screen.right - w).max(screen.left));
        // Below the area if there is room, else above it, else inside.
        let top = if a.bottom + gap + h <= screen.bottom {
            a.bottom + gap
        } else if a.top - gap - h >= screen.top {
            a.top - gap - h
        } else {
            a.bottom.min(screen.bottom) - h - px(56.0)
        };
        let view = Self { canvas: Canvas::new(w, h)?, hud, scale, fonts, buttons, hovered: None, saving: false };
        view.draw();
        // SAFETY: our own windows; a region belongs to its window once set.
        unsafe {
            let t = px(BORDER).max(2);
            let outer = a.grow(t);
            let ring = CreateRectRgn(0, 0, outer.width(), outer.height());
            let hole = CreateRectRgn(t, t, t + a.width(), t + a.height());
            CombineRgn(Some(ring), Some(ring), Some(hole), RGN_DIFF);
            let _ = DeleteObject(hole.into());
            SetWindowRgn(border, Some(ring), true);
            let quiet = SWP_SHOWWINDOW | SWP_NOACTIVATE;
            if view.hud.border {
                let _ = SetWindowPos(border, Some(HWND_TOPMOST), outer.left, outer.top, outer.width(), outer.height(), quiet);
            }
            let _ = SetWindowPos(panel, Some(HWND_TOPMOST), left, top, w, h, quiet);
            let _ = InvalidateRect(Some(border), None, false);
            let _ = InvalidateRect(Some(panel), None, false);
        }
        Ok(view)
    }

    pub fn accent(&self) -> u32 {
        self.hud.accent
    }

    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    pub fn set_text(&mut self, text: String) {
        if !self.saving {
            self.hud.text = text;
            self.draw();
        }
    }

    pub fn set_saving(&mut self, progress: Option<String>) {
        self.hud.text = progress.unwrap_or_else(|| "Saving…".into());
        self.saving = true;
        self.hovered = None;
        self.buttons.clear();
        self.draw();
    }

    pub fn button_at(&self, p: (i32, i32)) -> Option<HudButton> {
        self.buttons.iter().find(|b| b.1.contains(p)).map(|b| b.0)
    }

    pub fn draw(&self) {
        let px = |v: f32| (v * self.scale).round() as i32;
        let c = &self.canvas;
        c.fill(&c.bounds(), 0x1d2025);
        let dot = px(9.0);
        c.disc(&Rect::new(px(16.0), (c.height - dot) / 2, dot, dot), if self.saving { 0x9a9fab } else { 0xff5a5a });
        let text = Rect { left: px(34.0), top: 0, right: c.width, bottom: c.height };
        c.text(&self.hud.text, &text, &self.fonts.0, 0xe8e9ec, DT_VCENTER | DT_SINGLELINE);
        for ((id, area), (_, name)) in self.buttons.iter().zip(&self.hud.buttons) {
            let main = *id == HudButton::Done;
            let lit = self.hovered == Some(*id);
            let back = match (main, lit) {
                (true, false) => 0xe8e9ec,
                (true, true) => 0xffffff,
                (false, false) => 0x2b2f37,
                (false, true) => 0x3a3f4a,
            };
            c.fill(area, back);
            c.text(name, area, &self.fonts.1, if main { 0x16181c } else { 0xe8e9ec }, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits_on_the_panel() {
        for scale in [1.0, 1.25, 2.0] {
            let hud = Hud {
                area: Rect::new(100, 100, 400, 300),
                text: LONGEST.into(),
                buttons: vec![(HudButton::Done, "Stop and save"), (HudButton::Cancel, "Discard")],
                accent: 0x7c8cff,
                border: true,
            };
            // Without windows only the drawing happens.
            let view = HudView::show(hud, HWND::default(), HWND::default(), &Rect::new(0, 0, 1920, 1080), scale).unwrap();
            let canvas = view.canvas();
            let first = view.buttons[0].1;
            for text in [LONGEST, "Scrolling: 30000 px", "Making it smaller: 100%"] {
                let end = (34.0 * scale) as i32 + canvas.text_width(text, &view.fonts.0);
                assert!(end <= first.left, "{text} at {scale}: {end} > {}", first.left);
            }
            assert!(view.buttons.iter().all(|b| b.1.intersect(&canvas.bounds()) == b.1));
            let middle = |r: Rect| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            assert_eq!(view.button_at(middle(view.buttons[1].1)), Some(HudButton::Cancel));
            assert_eq!(view.button_at((5, 5)), None);
            let mut view = view;
            let done = middle(view.buttons[0].1);
            view.set_saving(None);
            view.set_text("Recording 0:09".into());
            assert_eq!((view.hud.text.as_str(), view.button_at(done)), ("Saving…", None), "one press is enough");
            view.set_saving(Some("Making it smaller: 40%".into()));
            assert_eq!(view.hud.text, "Making it smaller: 40%");
            let canvas = view.canvas();
            // To look at: SCREENVAULT_DUMP=panel.ppm
            if let (Ok(file), true) = (std::env::var("SCREENVAULT_DUMP"), scale == 2.0) {
                let mut out = format!("P6 {} {} 255\n", canvas.width, canvas.height).into_bytes();
                out.extend(canvas.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
                std::fs::write(file, out).unwrap();
            }
        }
    }
}
