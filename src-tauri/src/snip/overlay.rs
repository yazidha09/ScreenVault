//! What is on screen while the user picks an area: the frozen desktop, darkened except for the
//! selection, with a size label, a magnifier and a bar to choose what to do with the area.
//!
//! Every pointer move repaints only the rectangle that changed, in memory, and copies it to the
//! window in one go. There is no timer and no animation: the picture is always as new as the pointer.

use super::gdi::{Canvas, Font};
use super::geometry::{beside, label_for, Rect};
use super::Mode;
use windows::core::Result;
use windows::Win32::Graphics::Gdi::*;

const PANEL: u32 = 0x16181c;
const TEXT: u32 = 0xe8e9ec;
const MUTED: u32 = 0x9a9fab;
/// Magnified pixels on each side of the one under the pointer.
const REACH: i32 = 8;
/// At 96 dpi.
const BAR_HEIGHT: f32 = 76.0;
/// Pointer travel that turns a click into a drag.
const DRAG_START: i32 = 4;

pub struct Monitor {
    pub area: Rect,
    /// 1.0 at 96 dpi.
    pub scale: f32,
}

pub struct Window {
    pub area: Rect,
    /// As a number, to look up its program later.
    pub handle: isize,
    pub title: String,
}

struct Fonts {
    scale: f32,
    normal: Font,
    bold: Font,
}

impl Fonts {
    fn new(scale: f32) -> Self {
        Self { scale, normal: Font::new((13.0 * scale) as i32, false), bold: Font::new((13.0 * scale) as i32, true) }
    }
}

/// The modes as they appear in the bar: what it is called and its key.
const MODES: [(Mode, &str, &str); 7] = [
    (Mode::Image, "Screenshot", "P"),
    (Mode::Edit, "Draw or blur", "E"),
    (Mode::Text, "Copy text", "T"),
    (Mode::Table, "Copy table", "X"),
    (Mode::Scroll, "Scrolling page", "S"),
    (Mode::Video, "Record video", "V"),
    (Mode::Gif, "Record GIF", "G"),
];

/// Positions of everything drawn on top of the desktop.
#[derive(Clone, Copy, PartialEq, Default)]
struct Layout {
    selection: Rect,
    label: Rect,
    magnifier: Rect,
    bar: Rect,
    /// The question how to save several parts.
    choice: Rect,
}

pub struct Overlay {
    shot: Canvas,
    dark: Canvas,
    back: Canvas,
    /// Windows from front to back, in overlay coordinates like everything here.
    windows: Vec<Window>,
    monitors: Vec<Monitor>,
    fonts: Fonts,
    accent: u32,
    pub mode: Mode,
    pointer: (i32, i32),
    /// The bar is at the bottom, to reach what it covers at the top.
    pub bar_low: bool,
    /// The pointer is over the bar; what was selected before stays selected.
    over_bar: bool,
    /// Whether it was when last drawn.
    bar_lit: bool,
    resting: Rect,
    /// Where the button went down.
    start: Option<(i32, i32)>,
    dragging: bool,
    /// While Space is held, the pointer moves the whole selection.
    pub moving: bool,
    /// Parts marked with Ctrl, to be captured together, in order.
    pub marked: Vec<Rect>,
    /// Asking whether the marked parts become one picture or several.
    pub choosing: bool,
    /// Measuring distances instead of selecting (key M).
    pub measuring: bool,
    /// Shift is down: the ruler stays horizontal or vertical.
    pub straight: bool,
    /// From where to where it measures.
    ruler: Option<((i32, i32), (i32, i32))>,
    drawn: Layout,
}

impl Overlay {
    pub fn new(shot: Canvas, windows: Vec<Window>, monitors: Vec<Monitor>, accent: u32, mode: Mode) -> Result<Self> {
        let (w, h) = (shot.width, shot.height);
        let mut dark = Canvas::new(w, h)?;
        for (d, s) in dark.pixels_mut().iter_mut().zip(shot.pixels()) {
            *d = (s >> 1 & 0x7f_7f7f) + (s >> 4 & 0x0f_0f0f); // 56% brightness
        }
        let back = Canvas::new(w, h)?;
        Ok(Self {
            shot,
            dark,
            back,
            windows,
            monitors,
            fonts: Fonts::new(1.0),
            accent,
            mode,
            pointer: (0, 0),
            bar_low: false,
            over_bar: false,
            bar_lit: false,
            resting: Rect::default(),
            start: None,
            dragging: false,
            moving: false,
            marked: Vec::new(),
            choosing: false,
            measuring: false,
            straight: false,
            ruler: None,
            drawn: Layout::default(),
        })
    }

    pub fn bounds(&self) -> Rect {
        self.shot.bounds()
    }

    fn monitor(&self) -> &Monitor {
        let here = self.monitors.iter().find(|m| m.area.contains(self.pointer));
        here.or(self.monitors.first()).expect("there is always a monitor")
    }

    pub fn screen(&self) -> Rect {
        self.monitor().area
    }

    /// What would be captured right now.
    pub fn selection(&self) -> Rect {
        if let (Some(start), true) = (self.start, self.dragging) {
            return Rect::between(start, self.pointer).intersect(&self.bounds());
        }
        if self.over_bar {
            return self.resting;
        }
        self.window_at(self.pointer).map_or(self.monitor().area, |w| w.area)
    }

    fn window_at(&self, p: (i32, i32)) -> Option<&Window> {
        self.windows.iter().find(|w| w.area.contains(p))
    }

    /// The window that was clicked to select `area`, rather than an area dragged.
    pub fn clicked(&self, area: &Rect) -> Option<isize> {
        self.window_at(self.pointer).filter(|w| !self.dragging && w.area == *area).map(|w| w.handle)
    }

    /// The window that `area` shows: the clicked one, or else the one that fills most of it. None if
    /// the area is a mixture or mostly desktop.
    pub fn subject(&self, area: &Rect) -> Option<&Window> {
        let clicked = self.window_at(self.pointer).filter(|w| !self.dragging && w.area == *area);
        if clicked.is_some() {
            return clicked;
        }
        const GRID: i32 = 16;
        let mut votes: Vec<(&Window, i32)> = Vec::new();
        for i in 0..GRID * GRID {
            let along = |from: i32, length: i32, step: i32| from + length * (2 * step + 1) / (2 * GRID);
            let p = (along(area.left, area.width(), i % GRID), along(area.top, area.height(), i / GRID));
            let Some(w) = self.window_at(p) else { continue };
            match votes.iter_mut().find(|v| std::ptr::eq(v.0, w)) {
                Some(v) => v.1 += 1,
                None => votes.push((w, 1)),
            }
        }
        let (window, count) = votes.into_iter().max_by_key(|v| v.1)?;
        (count * 2 > GRID * GRID).then_some(window)
    }

    pub fn point_at(&mut self, p: (i32, i32)) {
        let p = (p.0.clamp(0, self.shot.width - 1), p.1.clamp(0, self.shot.height - 1));
        if let (true, Some(start)) = (self.measuring, self.start) {
            let end = match self.straight {
                true if (p.0 - start.0).abs() >= (p.1 - start.1).abs() => (p.0, start.1),
                true => (start.0, p.1),
                false => p,
            };
            self.ruler = Some((start, end));
        }
        if let Some(s) = &mut self.start {
            if self.moving && self.dragging {
                s.0 += p.0 - self.pointer.0;
                s.1 += p.1 - self.pointer.1;
            }
            self.dragging |= (p.0 - s.0).abs().max((p.1 - s.1).abs()) >= DRAG_START;
        }
        if self.start.is_none() {
            let over = self.drawn.bar.contains(p);
            if over && !self.over_bar {
                self.resting = self.selection();
            }
            self.over_bar = over;
        }
        self.pointer = p;
    }

    /// Starts a selection, or chooses the mode under the pointer. True if that has changed the bar.
    pub fn press(&mut self) -> bool {
        if self.over_bar {
            let chosen = self.buttons(&self.drawn.bar).into_iter().find(|b| b.1.contains(self.pointer));
            if let Some((mode, _)) = chosen {
                self.measure(false);
                self.mode = mode;
                if mode != Mode::Image {
                    self.marked.clear(); // only screenshots are taken in several parts
                }
            }
            return true;
        }
        self.start = Some(self.pointer);
        self.dragging = false;
        if self.measuring {
            self.ruler = Some((self.pointer, self.pointer));
        }
        false
    }

    /// Switches between measuring and selecting.
    pub fn measure(&mut self, on: bool) {
        self.measuring = on;
        self.ruler = None;
        self.start = None;
        self.dragging = false;
    }

    /// What the ruler shows: "240 px", and its width and height when it is not straight.
    pub fn length(&self) -> Option<String> {
        let (a, b) = self.ruler?;
        let (dx, dy) = ((b.0 - a.0).abs(), (b.1 - a.1).abs());
        let length = ((dx * dx + dy * dy) as f64).sqrt().round() as i64;
        Some(if dx == 0 || dy == 0 { format!("{length} px") } else { format!("{length} px ({dx} × {dy})") })
    }

    /// Ends a drag without capturing. False if there was none.
    pub fn release_drag(&mut self) -> bool {
        self.dragging = false;
        self.start.take().is_some()
    }

    pub fn is_pressed(&self) -> bool {
        self.start.is_some()
    }

    /// Colour under the pointer as `#RRGGBB`.
    pub fn color(&self) -> String {
        format!("#{:06X}", self.shot.pixel(self.pointer))
    }

    /// The selected pixels as RGBA.
    pub fn crop(&self, area: &Rect) -> (Vec<u8>, u32, u32) {
        let a = area.intersect(&self.bounds());
        let all = self.shot.pixels();
        let mut out = Vec::with_capacity((a.width() * a.height() * 4) as usize);
        for y in a.top..a.bottom {
            let row = (y * self.shot.width) as usize;
            for p in &all[row + a.left as usize..row + a.right as usize] {
                let [b, g, r, _] = p.to_le_bytes();
                out.extend_from_slice(&[r, g, b, 255]);
            }
        }
        (out, a.width() as u32, a.height() as u32)
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.fonts.scale).round() as i32
    }

    fn label_text(&self) -> String {
        if self.measuring {
            return self.length().unwrap_or_default();
        }
        let s = self.selection();
        format!("{} × {}", s.width(), s.height())
    }

    fn hints(&self) -> Vec<(&'static str, &'static str)> {
        if !self.marked.is_empty() {
            return vec![("Ctrl", "Mark one more"), ("Enter", "Done"), ("Backspace", "Unmark the last"), ("Esc", "Cancel")];
        }
        if self.measuring {
            return vec![("", "Drag to measure"), ("Shift", "Straight"), ("C", "Copy the length"), ("M", "Back to capturing"), ("Esc", "Cancel")];
        }
        let what = match self.mode {
            Mode::Image => "Drag an area or click a window. Hold Ctrl for several",
            Mode::Edit => "Select an area, then draw on it",
            Mode::Text => "Select text to copy",
            Mode::Table => "Select a table to copy",
            Mode::Scroll => "Select the part that scrolls",
            Mode::Video | Mode::Gif => "Drag an area, or click a window to follow it",
        };
        let bar = if self.bar_low { "Bar to top" } else { "Bar to bottom" };
        vec![("", what), ("F", "Full screen"), ("R", "Last area"), ("D", "Timer"), ("C", "Copy color"), ("M", "Measure"), ("B", bar), ("Esc", "Cancel")]
    }

    fn button_width(&self, (_, name, key): &(Mode, &str, &str)) -> i32 {
        self.back.text_width(name, &self.fonts.bold) + self.back.text_width(key, &self.fonts.normal) + self.px(34.0)
    }

    /// Where each mode's button is in the bar.
    fn buttons(&self, bar: &Rect) -> Vec<(Mode, Rect)> {
        let mut x = bar.left + (bar.width() - MODES.iter().map(|m| self.button_width(m)).sum::<i32>()) / 2;
        let button = |m: &(Mode, &str, &str)| {
            let area = Rect::new(x, bar.top + self.px(6.0), self.button_width(m), self.px(34.0));
            x = area.right;
            (m.0, area)
        };
        MODES.iter().map(button).collect()
    }

    /// Width of one hint: key, small gap, description.
    fn hint_width(&self, (key, what): (&str, &str)) -> i32 {
        let key_width = if key.is_empty() { 0 } else { self.back.text_width(key, &self.fonts.bold) + self.px(7.0) };
        key_width + self.back.text_width(what, &self.fonts.normal)
    }

    /// The two answers, and where they are: one picture, or separate ones.
    fn choice_buttons(&self, panel: &Rect) -> [(bool, Rect); 2] {
        let pad = self.px(16.0);
        let width = (panel.width() - 3 * pad) / 2;
        let top = panel.top + self.px(54.0);
        let height = self.px(42.0);
        [(true, Rect::new(panel.left + pad, top, width, height)), (false, Rect::new(panel.left + 2 * pad + width, top, width, height))]
    }

    /// While choosing: true for one picture, false for separate ones, if the pointer is on a button.
    pub fn choice_at(&self) -> Option<bool> {
        self.choice_buttons(&self.drawn.choice).into_iter().find(|b| b.1.contains(self.pointer)).map(|b| b.0)
    }

    fn layout(&self) -> Layout {
        let screen = self.screen();
        if self.choosing {
            let (w, h) = (self.px(460.0), self.px(150.0));
            let choice = Rect::new(screen.left + (screen.width() - w) / 2, screen.top + (screen.height() - h) / 2, w, h);
            return Layout { choice, ..Layout::default() };
        }
        // Once parts are marked, only they and a part being dragged are lit: lighting the whole window
        // under the pointer would hide which parts are marked. A click still takes that window.
        let selection = if self.measuring {
            Rect::default()
        } else if self.marked.is_empty() || self.dragging {
            self.selection()
        } else {
            Rect::default()
        };
        // The ruler's length goes where a selection's size would, beside the line.
        let ruled = self.ruler.filter(|r| r.0 != r.1).map(|(a, b)| Rect::between(a, b).grow(self.px(4.0)));
        let label_size = (self.back.text_width(&self.label_text(), &self.fonts.bold) + self.px(18.0), self.px(26.0));
        let side = self.px(8.0) * (2 * REACH + 1);
        let bar = if self.dragging && !self.measuring {
            Rect::default()
        } else {
            let buttons = MODES.iter().map(|m| self.button_width(m)).sum::<i32>() + self.px(12.0);
            let hints = self.hints().iter().map(|h| self.hint_width(*h) + self.px(20.0)).sum::<i32>() + self.px(20.0);
            let (width, height) = (buttons.max(hints), self.px(BAR_HEIGHT));
            let top = if self.bar_low { screen.bottom - self.px(60.0) - height } else { screen.top + self.px(20.0) };
            Rect::new(screen.left + (screen.width() - width) / 2, top, width, height)
        };
        Layout {
            selection,
            label: match ruled {
                Some(r) if self.measuring => label_for(&r, label_size, self.px(7.0), &screen),
                _ if selection.is_empty() => Rect::default(),
                _ => label_for(&selection, label_size, self.px(7.0), &screen),
            },
            magnifier: if self.over_bar {
                Rect::default()
            } else {
                beside(self.pointer, (side, side + self.px(26.0)), self.px(22.0), &screen)
            },
            bar,
            choice: Rect::default(),
        }
    }

    /// Draws what changed since the last call and returns that area.
    pub fn draw(&mut self, everything: bool) -> Rect {
        let scale = self.monitor().scale;
        if scale != self.fonts.scale {
            self.fonts = Fonts::new(scale);
        }
        let (old, new) = (self.drawn, self.layout());
        let border = self.px(2.0).max(1);
        let mut dirty = new.magnifier.union(&old.magnifier);
        // The question stands alone and changes little: drawn whole. So is a ruler: it can go anywhere.
        if everything || self.choosing || old.choice != new.choice || self.measuring {
            dirty = self.bounds();
        } else if old != new || self.dragging {
            for (a, b) in [(old.selection, new.selection), (old.label, new.label), (old.bar, new.bar)] {
                if a != b {
                    dirty = dirty.union(&a.grow(border)).union(&b.grow(border));
                }
            }
        }
        if old.selection != new.selection {
            dirty = dirty.union(&new.label); // another size, even if the label stays where it is
        }
        if self.over_bar || self.bar_lit {
            dirty = dirty.union(&new.bar); // the button under the pointer is lit
        }
        self.bar_lit = self.over_bar;
        let dirty = dirty.intersect(&self.bounds());

        // Measuring needs the screen as it is, not dimmed.
        if self.measuring { &self.shot } else { &self.dark }.copy_to(self.back.dc, &dirty);
        if let (true, Some((a, b))) = (self.measuring, self.ruler) {
            let thick = self.px(2.0).max(1);
            self.back.line(a, b, thick + 2, 0x000000); // readable on light and dark alike
            self.back.line(a, b, thick, self.accent);
            for end in [a, b] {
                let dot = self.px(7.0);
                self.back.disc(&Rect::new(end.0 - dot / 2, end.1 - dot / 2, dot, dot), self.accent);
            }
        }
        for (i, part) in self.marked.iter().enumerate() {
            self.shot.copy_to(self.back.dc, &part.intersect(&dirty));
            self.back.frame(part, border, self.accent);
            self.draw_number(i + 1, part);
        }
        if !new.selection.is_empty() {
            self.shot.copy_to(self.back.dc, &new.selection.intersect(&dirty));
            self.back.frame(&new.selection, border, self.accent);
        }
        if !new.label.is_empty() {
            self.draw_label(&new.label);
        }
        if !new.choice.is_empty() {
            self.draw_choice(&new.choice);
        }
        if !new.bar.is_empty() {
            self.draw_bar(&new.bar);
        }
        if !new.magnifier.is_empty() {
            self.draw_magnifier(&new.magnifier);
        }
        self.drawn = new;
        dirty
    }

    pub fn copy_to(&self, window: HDC, area: &Rect) {
        self.back.copy_to(window, area);
    }

    /// The number of a marked part, in its top left corner.
    fn draw_number(&self, number: usize, part: &Rect) {
        // On the corner, half outside, so that it covers as little of the part as it can.
        let size = self.px(24.0);
        let (x, y) = (part.left - size / 2, part.top - size / 2);
        let (x, y) = (x.clamp(0, (self.shot.width - size).max(0)), y.clamp(0, (self.shot.height - size).max(0)));
        let badge = Rect::new(x, y, size, size);
        self.back.disc(&badge, self.accent);
        let text = number.to_string();
        self.back.text(&text, &badge, &self.fonts.bold, on_accent(self.accent), DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    }

    fn draw_choice(&self, area: &Rect) {
        self.back.fill(area, PANEL);
        self.back.frame(&area.grow(-1), 1, 0x363a43);
        let title = Rect { left: area.left + self.px(18.0), top: area.top + self.px(14.0), bottom: area.top + self.px(42.0), ..*area };
        let parts = match self.marked.len() {
            1 => "1 part marked. Save it as".to_string(),
            n => format!("{n} parts marked. Save them as"),
        };
        self.back.text(&parts, &title, &self.fonts.bold, TEXT, DT_VCENTER | DT_SINGLELINE);
        for ((together, cell), (name, key)) in self.choice_buttons(area).into_iter().zip([("One picture", "Enter"), ("Separate pictures", "S")]) {
            let hovered = cell.contains(self.pointer);
            let fill = match (together, hovered) {
                (true, _) => self.accent,
                (false, true) => 0x3a3f4a,
                (false, false) => 0x2b2f37,
            };
            self.back.fill(&cell, fill);
            if together && hovered {
                self.back.frame(&cell, self.px(2.0).max(1), TEXT);
            }
            let (shade, key_shade) = if together { (on_accent(self.accent), on_accent(self.accent)) } else { (TEXT, MUTED) };
            let text = Rect { left: cell.left + self.px(14.0), ..cell };
            self.back.text(name, &text, &self.fonts.bold, shade, DT_VCENTER | DT_SINGLELINE);
            let text = Rect { right: cell.right - self.px(14.0), ..cell };
            self.back.text(key, &text, &self.fonts.normal, key_shade, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        }
        let hint = Rect { top: area.bottom - self.px(40.0), bottom: area.bottom - self.px(10.0), ..*area };
        let back = "Esc: go back and mark more";
        self.back.text(back, &hint, &self.fonts.normal, MUTED, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    }

    fn draw_label(&self, area: &Rect) {
        self.back.fill(area, PANEL);
        self.back.text(&self.label_text(), area, &self.fonts.bold, TEXT, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    }

    fn draw_bar(&self, area: &Rect) {
        self.back.fill(area, PANEL);
        self.back.frame(&area.grow(-1), 1, 0x363a43);
        for ((mode, cell), (_, name, key)) in self.buttons(area).into_iter().zip(MODES) {
            let chosen = mode == self.mode;
            let hovered = self.over_bar && cell.contains(self.pointer);
            if chosen || hovered {
                self.back.fill(&cell.grow(-self.px(2.0)), if chosen { self.accent } else { 0x2b2f37 });
            }
            let (shade, key_shade) = if chosen { (on_accent(self.accent), on_accent(self.accent)) } else { (TEXT, MUTED) };
            let text = Rect { left: cell.left + self.px(12.0), ..cell };
            self.back.text(name, &text, &self.fonts.bold, shade, DT_VCENTER | DT_SINGLELINE);
            let text = Rect { right: cell.right - self.px(12.0), ..cell };
            self.back.text(key, &text, &self.fonts.normal, key_shade, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        }
        let hints = self.hints();
        let total = hints.iter().map(|h| self.hint_width(*h)).sum::<i32>() + self.px(20.0) * (hints.len() as i32 - 1);
        let mut x = area.left + (area.width() - total) / 2;
        for (key, what) in hints {
            let mut cell = Rect { left: x, top: area.top + self.px(42.0), right: area.right, bottom: area.bottom - self.px(6.0) };
            if !key.is_empty() {
                self.back.text(key, &cell, &self.fonts.bold, self.accent, DT_VCENTER | DT_SINGLELINE);
                cell.left += self.back.text_width(key, &self.fonts.bold) + self.px(7.0);
            }
            let shade = if key.is_empty() { TEXT } else { MUTED };
            self.back.text(what, &cell, &self.fonts.normal, shade, DT_VCENTER | DT_SINGLELINE);
            x += self.hint_width((key, what)) + self.px(20.0);
        }
    }

    fn draw_magnifier(&self, area: &Rect) {
        let zoom = self.px(8.0);
        let count = 2 * REACH + 1;
        let view = Rect::new(area.left, area.top, zoom * count, zoom * count);
        self.back.fill(area, PANEL);
        // Only the part that exists, when the pointer is near the edge of the desktop.
        let source = Rect::new(self.pointer.0 - REACH, self.pointer.1 - REACH, count, count);
        let real = source.intersect(&self.bounds());
        let (x, y) = (view.left + (real.left - source.left) * zoom, view.top + (real.top - source.top) * zoom);
        // SAFETY: both device contexts belong to live canvases.
        unsafe {
            let _ = StretchBlt(
                self.back.dc,
                x,
                y,
                real.width() * zoom,
                real.height() * zoom,
                Some(self.shot.dc),
                real.left,
                real.top,
                real.width(),
                real.height(),
                SRCCOPY,
            );
        }
        let center = Rect::new(view.left + REACH * zoom, view.top + REACH * zoom, zoom, zoom);
        self.back.frame(&center, 1, 0x000000);
        self.back.frame(&center.grow(1), 1, 0xffffff);
        let caption = Rect { top: view.bottom, ..*area };
        let swatch = Rect { right: caption.left + self.px(26.0), ..caption };
        self.back.fill(&swatch, self.shot.pixel(self.pointer));
        let text = Rect { left: swatch.right + self.px(8.0), ..caption };
        self.back.text(&self.color(), &text, &self.fonts.normal, TEXT, DT_VCENTER | DT_SINGLELINE);
        self.back.frame(&area.grow(-1), 1, 0x363a43);
    }
}

/// Dark or light text, whichever is readable on the accent colour.
pub(super) fn on_accent(accent: u32) -> u32 {
    let (r, g, b) = (accent >> 16 & 255, accent >> 8 & 255, accent & 255);
    if r * 3 + g * 6 + b > 1_150 { 0x0c0e1a } else { 0xffffff }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 400 x 300 desktop whose pixel colour encodes its position, with two windows.
    fn overlay() -> Overlay {
        let mut shot = Canvas::new(400, 300).unwrap();
        for (i, p) in shot.pixels_mut().iter_mut().enumerate() {
            *p = i as u32;
        }
        let window = |area, title: &str| Window { area, handle: if title == "front" { 1 } else { 2 }, title: title.into() };
        let windows =
            vec![window(Rect::new(50, 50, 100, 80), "front"), window(Rect::new(20, 20, 300, 200), "behind")];
        let monitors = vec![Monitor { area: Rect::new(0, 0, 400, 300), scale: 1.0 }];
        Overlay::new(shot, windows, monitors, 0x7c8cff, Mode::Image).unwrap()
    }

    #[test]
    fn the_ruler_measures_without_selecting() {
        let mut o = overlay();
        o.measure(true);
        o.draw(true); // nothing measured yet
        o.point_at((10, 120));
        o.draw(false);
        o.press();
        o.point_at((250, 120));
        assert_eq!(o.length().as_deref(), Some("240 px"));
        assert!(o.layout().selection.is_empty(), "nothing is selected while measuring");
        assert!(!o.layout().label.is_empty(), "the length is shown");
        o.point_at((130, 280));
        assert_eq!(o.length().as_deref(), Some("200 px (120 × 160)"));
        o.straight = true;
        o.point_at((250, 160));
        assert_eq!(o.length().as_deref(), Some("240 px"), "Shift keeps it horizontal");
        o.point_at((30, 290));
        assert_eq!(o.length().as_deref(), Some("170 px"), "or vertical");
        assert!(o.release_drag());
        assert_eq!(o.length().as_deref(), Some("170 px"), "it stays after letting go");
        o.draw(true);
        o.measure(false);
        assert_eq!(o.length(), None);
        assert!(!o.layout().selection.is_empty(), "selecting again");
    }

    #[test]
    fn clicking_picks_the_front_window_or_the_screen() {
        let mut o = overlay();
        o.point_at((60, 60));
        assert_eq!(o.selection(), Rect::new(50, 50, 100, 80));
        o.point_at((200, 100));
        assert_eq!(o.selection(), Rect::new(20, 20, 300, 200));
        o.point_at((390, 290));
        assert_eq!(o.selection(), o.bounds());
        // A shaky click is still a click.
        o.point_at((60, 60));
        o.press();
        o.point_at((62, 61));
        assert_eq!(o.selection(), Rect::new(50, 50, 100, 80));
        // A clicked window can be followed while it is recorded; an area dragged over it cannot.
        assert_eq!(o.clicked(&o.selection()), Some(1));
        o.point_at((140, 120));
        assert_eq!(o.clicked(&o.selection()), None, "dragged");
        let mut o = overlay();
        o.point_at((390, 290));
        assert_eq!(o.clicked(&o.selection()), None, "the desktop is no window");
    }

    #[test]
    fn the_subject_is_the_window_that_fills_the_area() {
        let mut o = overlay();
        let title = |o: &Overlay, area: &Rect| o.subject(area).map(|w| w.title.clone());
        // Clicked, although another window covers part of it.
        o.point_at((200, 100));
        assert_eq!(title(&o, &o.selection()).as_deref(), Some("behind"));
        // Parts of windows, judged by what is visible there.
        assert_eq!(title(&o, &Rect::new(60, 60, 30, 30)).as_deref(), Some("front"));
        assert_eq!(title(&o, &Rect::new(140, 60, 60, 30)).as_deref(), Some("behind"));
        assert_eq!(title(&o, &Rect::new(60, 60, 3, 1)).as_deref(), Some("front"), "tiny areas");
        // Mostly desktop.
        assert_eq!(title(&o, &Rect::new(310, 210, 90, 90)), None);
    }

    #[test]
    fn dragging_selects_exact_pixels() {
        let mut o = overlay();
        o.point_at((110, 70));
        o.press();
        o.point_at((100, 50));
        let s = o.selection();
        assert_eq!(s, Rect { left: 100, top: 50, right: 111, bottom: 71 });
        let (rgba, w, h) = o.crop(&s);
        assert_eq!((w, h, rgba.len()), (11, 21, 11 * 21 * 4));
        let first = 50 * 400 + 100u32;
        assert_eq!(rgba[..4], [(first >> 16) as u8, (first >> 8) as u8, first as u8, 255]);
        // Space moves the selection, then the drag continues from there.
        o.moving = true;
        o.point_at((105, 55));
        assert_eq!(o.selection(), s.offset(5, 5));
        assert!(o.release_drag() && !o.release_drag());
        // Beyond the edge of the desktop.
        o.point_at((390, 290));
        o.press();
        o.moving = false;
        o.point_at((9999, 9999));
        assert_eq!(o.selection(), Rect { left: 390, top: 290, right: 400, bottom: 300 });
    }

    #[test]
    fn the_bar_chooses_a_mode_and_keeps_the_selection() {
        let mut o = Overlay::new(Canvas::new(1600, 700).unwrap(), vec![], vec![
            Monitor { area: Rect::new(0, 0, 1600, 700), scale: 1.0 },
        ], 0x7c8cff, Mode::Image).unwrap();
        o.windows.push(Window { area: Rect::new(100, 200, 900, 400), handle: 0, title: "w".into() });
        o.point_at((300, 300));
        o.draw(true);
        let window = o.selection();
        let bar = o.drawn.bar;
        assert_eq!(bar.intersect(&o.bounds()), bar, "fits on the screen");
        let buttons = o.buttons(&bar);
        assert!(buttons.windows(2).all(|b| b[0].1.right == b[1].1.left));
        assert!(buttons.iter().all(|b| b.1.intersect(&bar) == b.1));
        for (mode, area) in buttons {
            o.point_at((area.left + 5, area.top + 5));
            o.draw(false);
            assert_eq!(o.selection(), window);
            assert!(o.press() && !o.is_pressed());
            assert_eq!(o.mode, mode);
        }
        o.bar_low = true;
        o.draw(true);
        o.point_at((300, 300));
        assert!(!o.press() && o.is_pressed(), "elsewhere a press starts a selection");
        assert!(o.drawn.bar.top > 500);
    }

    #[test]
    fn several_parts_are_marked_and_then_one_of_two_answers_is_chosen() {
        let mut shot = Canvas::new(1400, 900).unwrap();
        shot.pixels_mut().iter_mut().enumerate().for_each(|(i, p)| *p = i as u32);
        let monitors = vec![Monitor { area: Rect::new(0, 0, 1400, 900), scale: 1.0 }];
        let mut o = Overlay::new(shot, vec![], monitors, 0x7c8cff, Mode::Image).unwrap();
        let window = Canvas::new(1400, 900).unwrap();
        let all = o.draw(true);
        o.copy_to(window.dc, &all);
        o.marked = vec![Rect::new(100, 100, 300, 60), Rect::new(100, 400, 500, 80)];
        // Marked parts are bright, like the selection, while the pointer moves elsewhere.
        for p in [(800, 600), (150, 120), (700, 300)] {
            o.point_at(p);
            let changed = o.draw(false);
            o.copy_to(window.dc, &changed);
        }
        let inside = (100 + 200, 400 + 50);
        assert_eq!(window.pixel(inside) & 0xff_ffff, o.shot.pixel(inside) & 0xff_ffff, "a marked part is not darkened");
        o.choosing = true;
        o.draw(true);
        let [(one, one_at), (several, several_at)] = o.choice_buttons(&o.drawn.choice);
        assert!(one && !several);
        assert!(o.drawn.choice.intersect(&o.bounds()) == o.drawn.choice && o.drawn.selection.is_empty());
        o.point_at((one_at.left + 5, one_at.top + 5));
        assert_eq!(o.choice_at(), Some(true));
        o.point_at((several_at.right - 5, several_at.bottom - 5));
        assert_eq!(o.choice_at(), Some(false));
        o.point_at((5, 5));
        assert_eq!(o.choice_at(), None);
        // Another mode than screenshots lets go of the marks.
        o.choosing = false;
        o.draw(true);
        let video = o.buttons(&o.drawn.bar).into_iter().find(|b| b.0 == Mode::Video).unwrap().1;
        o.point_at((video.left + 5, video.top + 5));
        o.draw(false);
        o.press();
        assert!(o.marked.is_empty() && o.mode == Mode::Video);
    }

    #[test]
    fn the_screen_always_shows_the_latest_state() {
        // Large enough that the magnifier does not happen to repaint everything else.
        let mut shot = Canvas::new(1400, 900).unwrap();
        shot.pixels_mut().iter_mut().enumerate().for_each(|(i, p)| *p = i as u32);
        let windows = vec![Window { area: Rect::new(50, 50, 500, 300), handle: 0, title: "w".into() }];
        let monitors = vec![Monitor { area: Rect::new(0, 0, 1400, 900), scale: 1.0 }];
        let mut o = Overlay::new(shot, windows, monitors, 0x7c8cff, Mode::Image).unwrap();
        // Stands for the window: it only gets the areas that are said to have changed.
        let window = Canvas::new(1400, 900).unwrap();
        o.point_at((60, 60));
        let all = o.draw(true);
        o.copy_to(window.dc, &all);
        // Over windows, then a drag away from a corner that stays, then back beyond it.
        let path = [(200, 100), (1390, 890), (300, 250), (490, 354), (680, 480), (1250, 770), (310, 260), (200, 30), (5, 5)];
        for (i, p) in path.into_iter().enumerate() {
            if i == 3 {
                o.press();
            }
            o.point_at(p);
            let changed = o.draw(false);
            o.copy_to(window.dc, &changed);
            o.draw(true);
            let differing = window.pixels().iter().zip(o.back.pixels()).filter(|(a, b)| **a & 0xff_ffff != **b & 0xff_ffff).count();
            assert_eq!(differing, 0, "step {i} at {p:?}");
        }
    }
}
