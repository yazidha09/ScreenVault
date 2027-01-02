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
/// Room for the microphone, at 96 dpi.
const MIC: f32 = 20.0;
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
    /// A microphone beside the text: it may be hearing you.
    pub microphone: bool,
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
        let mut x = px(50.0) + probe.text_width(LONGEST, &fonts.0) + if hud.microphone { px(MIC) } else { 0 };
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
        let mut left = px(34.0);
        if self.hud.microphone && !self.saving {
            microphone(c, (left + px(6.0), c.height / 2), self.scale, 0xe8e9ec);
            left += px(MIC);
        }
        let text = Rect { left, top: 0, right: c.width, bottom: c.height };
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

/// A small microphone centred on `center`: a rounded head in a cup, on a stand.
fn microphone(c: &Canvas, (cx, cy): (i32, i32), scale: f32, rgb: u32) {
    let px = |v: f32| (v * scale).round() as i32;
    // SAFETY: the pen is selected, used, put back and deleted within this call; stock objects need no cleanup.
    unsafe {
        let head = Rect { left: cx - px(3.0), top: cy - px(8.0), right: cx + px(3.0), bottom: cy + px(3.0) };
        let brush = SelectObject(c.dc, GetStockObject(DC_BRUSH));
        let pen = SelectObject(c.dc, GetStockObject(DC_PEN));
        SetDCBrushColor(c.dc, super::gdi::color(rgb));
        SetDCPenColor(c.dc, super::gdi::color(rgb));
        let round = px(6.0);
        let _ = RoundRect(c.dc, head.left, head.top, head.right, head.bottom, round, round);
        SelectObject(c.dc, brush);
        SelectObject(c.dc, pen);
        // The cup: the lower half of a circle around the head.
        let thick = CreatePen(PS_SOLID, px(1.6).max(1), super::gdi::color(rgb));
        let before = SelectObject(c.dc, thick.into());
        let (r, y) = (px(5.5), cy - px(2.0));
        let _ = Arc(c.dc, cx - r, y - r, cx + r, y + r, cx - r, y, cx + r, y);
        SelectObject(c.dc, before);
        let _ = DeleteObject(thick.into());
    }
    let stand = px(1.6).max(1);
    c.fill(&Rect { left: cx - stand / 2, right: cx - stand / 2 + stand, top: cy + px(3.5), bottom: cy + px(7.0) }, rgb);
    c.fill(&Rect { left: cx - px(3.5), right: cx + px(3.5), top: cy + px(7.0) - stand, bottom: cy + px(7.0) }, rgb);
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
                microphone: scale > 1.5,
            };
            // Without windows only the drawing happens.
            let view = HudView::show(hud, HWND::default(), HWND::default(), &Rect::new(0, 0, 1920, 1080), scale).unwrap();
            let canvas = view.canvas();
            let first = view.buttons[0].1;
            for text in [LONGEST, "Scrolling: 30000 px", "Making it smaller: 100%", "Step guide: 30 steps"] {
                let start = if view.hud.microphone { 34.0 + MIC } else { 34.0 };
                let end = (start * scale) as i32 + canvas.text_width(text, &view.fonts.0);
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

    #[test]
    fn the_microphone_shows_while_it_may_hear_you() {
        let make = |microphone| {
            let hud = Hud {
                area: Rect::new(100, 100, 400, 300),
                text: "Recording 0:05".into(),
                buttons: vec![(HudButton::Done, "Stop and save"), (HudButton::Cancel, "Discard")],
                accent: 0x7c8cff,
                border: true,
                microphone,
            };
            HudView::show(hud, HWND::default(), HWND::default(), &Rect::new(0, 0, 1920, 1080), 1.25).unwrap()
        };
        let light = |view: &HudView| {
            let c = view.canvas();
            // Between the red dot and where the text begins with a microphone.
            (44..62).flat_map(|x| (8..50).map(move |y| (x, y))).filter(|&p| c.pixel(p) & 0xffffff == 0xe8e9ec).count()
        };
        let (with, without) = (make(true), make(false));
        assert!(light(&with) > 20, "a microphone: {}", light(&with));
        assert!(without.canvas().width < with.canvas().width, "room is made for it");
        // To look at: SCREENVAULT_DUMP_MIC=mic.ppm
        if let Ok(file) = std::env::var("SCREENVAULT_DUMP_MIC") {
            let c = with.canvas();
            let mut out = format!("P6 {} {} 255\n", c.width, c.height).into_bytes();
            out.extend(c.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(file, out).unwrap();
        }
    }
}
