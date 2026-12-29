//! Drawing on the live screen: a see-through layer over every monitor that keeps what is drawn on it,
//! while everything underneath goes on as usual. Its own bar chooses pen, marker, arrow, box, laser (lines that
//! fade by themselves) and colour, undoes, clears, zooms in, lets the mouse reach the programs below for a while,
//! and takes a screenshot.
//!
//! The layer is an ordinary layered window, so screenshots and recordings include the drawing by
//! themselves. Only its bar is left out of them.

use super::gdi::{Canvas, Font, Wide};
use super::geometry::Rect;
use super::{hud, monitor_scale, paint as paint_window, set_dwm_flag, with_state, State};
use windows::core::Result;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use std::time::{Duration, Instant};

/// A laser line stays this long after it is drawn, then fades for `LASER_FADE`.
const LASER_HOLD: Duration = Duration::from_millis(700);
const LASER_FADE: Duration = Duration::from_millis(500);
const LASER_TIMER: usize = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Pen,
    /// Wide and see-through, to mark text.
    Marker,
    Arrow,
    Box,
    /// Like the pen, but gone a moment later: for pointing at things.
    Laser,
}

/// Red, yellow, green, blue, white, black.
pub const COLORS: [u32; 6] = [0xff3b30, 0xffcc00, 0x34c759, 0x0a84ff, 0xffffff, 0x1c1c1e];
/// Nearly invisible, but there: without it, clicks would go through the empty parts to the programs below.
const BACKGROUND: u32 = 0x0100_0000;
const PANEL: u32 = 0x16181c;
const TEXT: u32 = 0xe8e9ec;
const MUTED: u32 = 0x9a9fab;

#[derive(Clone, Debug)]
pub struct Stroke {
    pub tool: Tool,
    pub color: u32,
    pub width: f32,
    pub points: Vec<(f32, f32)>,
}

type Segment = ((f32, f32), (f32, f32));

impl Stroke {
    fn segments(&self) -> Vec<Segment> {
        let (Some(&a), Some(&b)) = (self.points.first(), self.points.last()) else { return Vec::new() };
        match self.tool {
            Tool::Pen | Tool::Marker | Tool::Laser if self.points.len() == 1 => vec![(a, a)],
            Tool::Pen | Tool::Marker | Tool::Laser => self.points.windows(2).map(|w| (w[0], w[1])).collect(),
            Tool::Box => vec![(a, (b.0, a.1)), ((b.0, a.1), b), (b, (a.0, b.1)), ((a.0, b.1), a)],
            Tool::Arrow => {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let length = (dx * dx + dy * dy).sqrt();
                if length < 1.0 {
                    return vec![(a, b)];
                }
                // The head: two strokes back from the tip, at 28 degrees, a few widths long.
                let head = (self.width * 4.5).max(14.0).min(length * 0.6);
                let (ux, uy) = (dx / length, dy / length);
                let (cos, sin) = (28f32.to_radians().cos(), 28f32.to_radians().sin());
                let wing = |s: f32| (b.0 - head * (ux * cos - s * uy * sin), b.1 - head * (uy * cos + s * ux * sin));
                vec![(a, b), (b, wing(1.0)), (b, wing(-1.0))]
            }
        }
    }

    fn opacity(&self) -> f32 {
        if self.tool == Tool::Marker { 0.38 } else { 1.0 }
    }

    /// Everything it covers.
    pub fn bounds(&self) -> Rect {
        let reach = self.width / 2.0 + 2.0;
        let mut out: Option<Rect> = None;
        for (a, b) in self.segments() {
            let r = Rect::between(
                ((a.0.min(b.0) - reach).floor() as i32, (a.1.min(b.1) - reach).floor() as i32),
                ((a.0.max(b.0) + reach).ceil() as i32, (a.1.max(b.1) + reach).ceil() as i32),
            );
            out = Some(out.map_or(r, |o| o.union(&r)));
        }
        out.unwrap_or_default()
    }
}

fn distance(p: (f32, f32), (a, b): Segment) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let along = dx * dx + dy * dy;
    let t = if along == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / along).clamp(0.0, 1.0) };
    let (x, y) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - x).powi(2) + (p.1 - y).powi(2)).sqrt()
}

/// How much of each pixel of `area` a stroke covers, 0 to 255. Each pixel keeps the most it was ever covered,
/// however often the stroke passes it, so that a marker does not darken where it overlaps itself.
struct Cover {
    area: Rect,
    values: Vec<u8>,
}

impl Cover {
    fn new(area: Rect) -> Self {
        Self { area, values: vec![0; (area.width().max(0) * area.height().max(0)) as usize] }
    }

    /// Adds one piece of a stroke; returns the pixels it may have changed.
    fn add(&mut self, segment: Segment, radius: f32) -> Rect {
        let (a, b) = segment;
        let reach = radius + 1.0;
        let touched = Rect::between(
            ((a.0.min(b.0) - reach).floor() as i32, (a.1.min(b.1) - reach).floor() as i32),
            ((a.0.max(b.0) + reach).ceil() as i32, (a.1.max(b.1) + reach).ceil() as i32),
        )
        .intersect(&self.area);
        let w = self.area.width();
        for y in touched.top..touched.bottom {
            let row = ((y - self.area.top) * w) as usize;
            for x in touched.left..touched.right {
                let c = (radius + 0.5 - distance((x as f32 + 0.5, y as f32 + 0.5), segment)).clamp(0.0, 1.0);
                let c = (c * 255.0).round() as u8;
                let value = &mut self.values[row + (x - self.area.left) as usize];
                if c > *value {
                    *value = c;
                }
            }
        }
        touched
    }

    /// Clears `part`, for a stroke that is drawn anew.
    fn clear(&mut self, part: &Rect) {
        let part = part.intersect(&self.area);
        if part.is_empty() {
            return;
        }
        let w = self.area.width();
        for y in part.top..part.bottom {
            let row = ((y - self.area.top) * w) as usize;
            self.values[row + (part.left - self.area.left) as usize..row + (part.right - self.area.left) as usize].fill(0);
        }
    }

    /// Shows the stroke in `part` of `pixels` (`width` wide): `under` with the stroke over it. `under` is
    /// laid out like `pixels`, or is `pixels` itself when it is `None`.
    fn show(&self, pixels: &mut [u32], under: Option<&[u32]>, width: i32, part: &Rect, color: u32, opacity: f32) {
        let part = part.intersect(&self.area);
        let channel = |shift: u32| (color >> shift & 255) as f32;
        let (r, g, b) = (channel(16), channel(8), channel(0));
        let w = self.area.width();
        for y in part.top..part.bottom {
            let row = ((y - self.area.top) * w) as usize;
            for x in part.left..part.right {
                let at = (y * width + x) as usize;
                let dst = under.map_or(pixels[at], |u| u[at]);
                let alpha = self.values[row + (x - self.area.left) as usize] as f32 / 255.0 * opacity;
                if alpha <= 0.0 {
                    pixels[at] = dst;
                    continue;
                }
                let mix = |src: f32, shift: u32| (src * alpha + (dst >> shift & 255) as f32 * (1.0 - alpha)).round().min(255.0) as u32;
                pixels[at] = mix(255.0, 24) << 24 | mix(r, 16) << 16 | mix(g, 8) << 8 | mix(b, 0);
            }
        }
    }
}

/// Draws `stroke` over premultiplied pixels (`0xAARRGGBB`), `width` by `height`.
#[cfg(test)]
fn paint(pixels: &mut [u32], width: i32, height: i32, stroke: &Stroke) {
    paint_in(pixels, width, height, stroke, &Rect::new(0, 0, width, height), 1.0);
}

/// Draws the part of `stroke` inside `clip`, `fade` from 0 (not at all) to 1.
fn paint_in(pixels: &mut [u32], width: i32, height: i32, stroke: &Stroke, clip: &Rect, fade: f32) {
    let area = stroke.bounds().intersect(clip).intersect(&Rect::new(0, 0, width, height));
    if area.is_empty() || fade <= 0.0 {
        return;
    }
    let mut cover = Cover::new(area);
    for segment in stroke.segments() {
        cover.add(segment, stroke.width / 2.0);
    }
    cover.show(pixels, None, width, &area, stroke.color, stroke.opacity() * fade);
}

/// How much of a laser line is left `age` after it was drawn.
fn laser_left(age: Duration) -> f32 {
    if age <= LASER_HOLD {
        1.0
    } else {
        (1.0 - (age - LASER_HOLD).as_secs_f32() / LASER_FADE.as_secs_f32()).max(0.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Button {
    Tool(Tool),
    Color(usize),
    Undo,
    Clear,
    /// The mouse goes to the programs below, or back to drawing.
    Through,
    Zoom,
    Shot,
    Close,
}

pub(super) struct Ink {
    layer_window: HWND,
    bar_window: HWND,
    /// Desktop position of the layer's top left corner.
    origin: (i32, i32),
    layer: Canvas,
    /// The layer before the stroke being drawn.
    base: Vec<u32>,
    /// What the stroke being drawn covers, over the whole layer, and the parts it has changed so far.
    cover: Cover,
    changed: Vec<Rect>,
    strokes: Vec<Stroke>,
    /// Laser lines, and when each was let go.
    fading: Vec<(Stroke, Instant)>,
    current: Option<Stroke>,
    zoom: Option<Zoom>,
    /// The bar without the keys, when it would not fit on the screen.
    compact: bool,
    tool: Tool,
    color: usize,
    through: bool,
    scale: f32,
    accent: u32,
    bar: Canvas,
    bar_area: Rect,
    fonts: (Font, Font),
    hovered: Option<Button>,
}

const LAYER: &str = "ScreenVaultInk";
const BAR: &str = "ScreenVaultInkBar";
const ZOOM: &str = "ScreenVaultInkZoom";

pub(super) fn register() -> Result<()> {
    // SAFETY: plain class registration; the names outlive the calls.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        for (name, cursor) in [(LAYER, IDC_CROSS), (BAR, IDC_HAND), (ZOOM, IDC_ARROW)] {
            let class = Wide::new(name);
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(match name {
                    LAYER => layer_proc,
                    BAR => bar_proc,
                    _ => zoom_proc,
                }),
                hInstance: instance,
                hCursor: LoadCursorW(None, cursor)?,
                lpszClassName: class.ptr(),
                ..Default::default()
            });
        }
    }
    Ok(())
}

impl Ink {
    fn start(accent: u32) -> Result<Self> {
        // SAFETY: windows of our own, destroyed in `Drop`; plain queries.
        unsafe {
            let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
            let instance = GetModuleHandleW(None)?.into();
            let make = |name: &str, ex: WINDOW_EX_STYLE| -> Result<HWND> {
                let class = Wide::new(name);
                CreateWindowExW(ex, class.ptr(), class.ptr(), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance), None)
            };
            let layer_window = make(LAYER, WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED)?;
            let bar_window = make(BAR, WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)?;
            set_dwm_flag(layer_window, DWMWA_TRANSITIONS_FORCEDISABLED, true);
            set_dwm_flag(bar_window, DWMWA_TRANSITIONS_FORCEDISABLED, true);
            hud::hide_from_captures(bar_window); // the drawing is in screenshots, its tools are not
            let round = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(bar_window, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const round).cast(), size_of_val(&round) as u32);
            let mut layer = Canvas::new(w, h)?;
            layer.pixels_mut().fill(BACKGROUND);
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY);
            let scale = monitor_scale(monitor);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let screen: Rect = info.rcMonitor.into();
            let fonts = (Font::new((13.0 * scale) as i32, false), Font::new((13.0 * scale) as i32, true));
            let mut ink = Self {
                layer_window,
                bar_window,
                origin: (x, y),
                layer,
                base: Vec::new(),
                cover: Cover::new(Rect::default()),
                changed: Vec::new(),
                strokes: Vec::new(),
                fading: Vec::new(),
                current: None,
                zoom: None,
                compact: false,
                tool: Tool::Pen,
                color: 0,
                through: false,
                scale,
                accent,
                bar: Canvas::new(1, 1)?,
                bar_area: Rect::default(),
                fonts,
                hovered: None,
            };
            ink.push(None);
            let _ = ShowWindow(layer_window, SW_SHOWNOACTIVATE);
            ink.place_bar(&screen)?;
            let _ = SetForegroundWindow(layer_window);
            Ok(ink)
        }
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    /// Shows the layer as it is now, or only `dirty` of it (in layer coordinates).
    fn push(&self, dirty: Option<Rect>) {
        let size = SIZE { cx: self.layer.width, cy: self.layer.height };
        let (to, from) = (POINT { x: self.origin.0, y: self.origin.1 }, POINT::default());
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let dirty: Option<RECT> = dirty.map(|d| d.intersect(&self.layer.bounds()).into());
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            hdcDst: HDC::default(),
            pptDst: &to,
            psize: &size,
            hdcSrc: self.layer.dc,
            pptSrc: &from,
            crKey: COLORREF(0),
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: dirty.as_ref().map_or(std::ptr::null(), |d| d as *const RECT),
        };
        // SAFETY: every pointer in `info` lives until the call returns; the canvas is alive.
        let _ = unsafe { UpdateLayeredWindowIndirect(self.layer_window, &info) };
    }

    /// Draws every stroke anew, after one was taken away.
    fn redraw(&mut self) {
        self.recompose(&self.layer.bounds(), Instant::now());
    }

    /// Draws `area` anew from the strokes, as they are at `now`: laser lines fade.
    fn recompose(&mut self, area: &Rect, now: Instant) {
        let area = area.intersect(&self.layer.bounds());
        if area.is_empty() {
            return;
        }
        let (w, h) = (self.layer.width, self.layer.height);
        let drawing = self.current.is_some();
        // While a line is being drawn, what is under it is redrawn, then the line over it again.
        let pixels: &mut [u32] = if drawing { &mut self.base } else { self.layer.pixels_mut() };
        for y in area.top..area.bottom {
            let row = (y * w) as usize;
            pixels[row + area.left as usize..row + area.right as usize].fill(BACKGROUND);
        }
        for s in &self.strokes {
            paint_in(pixels, w, h, s, &area, 1.0);
        }
        for (s, at) in &self.fading {
            paint_in(pixels, w, h, s, &area, laser_left(now.saturating_duration_since(*at)));
        }
        if let Some(stroke) = &self.current {
            let (color, opacity) = (stroke.color, stroke.opacity());
            self.cover.show(self.layer.pixels_mut(), Some(&self.base), w, &area, color, opacity);
        }
        self.push(Some(area));
    }

    /// Lets laser lines fade, and forgets those that have.
    fn tick(&mut self) {
        let now = Instant::now();
        let mut area: Option<Rect> = None;
        for (s, _) in &self.fading {
            let b = s.bounds();
            area = Some(area.map_or(b, |a| a.union(&b)));
        }
        let Some(area) = area else { return self.stop_ticking() };
        // Nothing changes while they are still held.
        if self.fading.iter().any(|(_, at)| now.saturating_duration_since(*at) > LASER_HOLD) {
            self.fading.retain(|(_, at)| now.saturating_duration_since(*at) < LASER_HOLD + LASER_FADE);
            self.recompose(&area, now);
        }
        if self.fading.is_empty() {
            self.stop_ticking();
        }
    }

    fn stop_ticking(&self) {
        // SAFETY: our own window and timer.
        let _ = unsafe { KillTimer(Some(self.layer_window), LASER_TIMER) };
    }

    fn width_of(&self, tool: Tool) -> f32 {
        self.scale
            * match tool {
                Tool::Pen => 4.0,
                Tool::Marker => 20.0,
                Tool::Arrow => 5.0,
                Tool::Box => 4.0,
                Tool::Laser => 6.0,
            }
    }

    fn press(&mut self, p: (i32, i32)) {
        let point = (p.0 as f32, p.1 as f32);
        // Kept from stroke to stroke: no time is lost making them again.
        self.base.clear();
        self.base.extend_from_slice(self.layer.pixels());
        if self.cover.area != self.layer.bounds() {
            self.cover = Cover::new(self.layer.bounds());
        } else {
            self.cover.values.fill(0);
        }
        self.changed.clear();
        self.current = Some(Stroke { tool: self.tool, color: COLORS[self.color], width: self.width_of(self.tool), points: vec![point] });
        self.drag(p, false);
    }

    /// Only what changed is drawn, so a long line costs no more at its end than at its start.
    fn drag(&mut self, p: (i32, i32), straight: bool) {
        let point = (p.0 as f32, p.1 as f32);
        let Some(stroke) = &mut self.current else { return };
        let freehand = matches!(stroke.tool, Tool::Pen | Tool::Marker | Tool::Laser);
        let anew = !freehand || straight; // the shape changes as a whole, not only at its end
        if freehand && !straight && stroke.points.len() > 1 && stroke.points.last() == Some(&point) {
            return;
        }
        if anew {
            stroke.points.truncate(1);
        }
        stroke.points.push(point);
        let (radius, color, opacity) = (stroke.width / 2.0, stroke.color, stroke.opacity());
        let segments = if anew {
            stroke.segments()
        } else {
            let n = stroke.points.len();
            vec![(stroke.points[n - 2], stroke.points[n - 1])]
        };
        let mut dirty: Option<Rect> = None;
        let mut grow = |r: Rect| dirty = Some(dirty.map_or(r, |d| d.union(&r)));
        let width = self.layer.width;
        let pixels = self.layer.pixels_mut();
        if anew {
            for part in self.changed.drain(..) {
                self.cover.clear(&part);
                self.cover.show(pixels, Some(&self.base), width, &part, color, opacity);
                grow(part);
            }
        }
        for segment in segments {
            let part = self.cover.add(segment, radius);
            self.cover.show(pixels, Some(&self.base), width, &part, color, opacity);
            self.changed.push(part);
            grow(part);
        }
        if let Some(dirty) = dirty.filter(|d| !d.is_empty()) {
            self.push(Some(dirty));
        }
    }

    fn release(&mut self) {
        if let Some(stroke) = self.current.take() {
            if stroke.tool == Tool::Laser {
                self.fading.push((stroke, Instant::now()));
                // SAFETY: our own window; the timer goes once nothing is left to fade.
                unsafe { SetTimer(Some(self.layer_window), LASER_TIMER, 33, None) };
            } else {
                self.strokes.push(stroke);
            }
        }
        self.changed.clear();
    }

    fn undo(&mut self) {
        if self.strokes.pop().is_some() {
            self.redraw();
        }
    }

    fn clear(&mut self) {
        self.strokes.clear();
        self.fading.clear();
        self.redraw();
    }

    /// The mouse to the programs below, or back to drawing. The drawing stays either way.
    fn set_through(&mut self, through: bool) {
        self.through = through;
        // SAFETY: our own window; only the click-through style changes.
        unsafe {
            let ex = GetWindowLongPtrW(self.layer_window, GWL_EXSTYLE);
            let ex = if through { ex | WS_EX_TRANSPARENT.0 as isize } else { ex & !(WS_EX_TRANSPARENT.0 as isize) };
            SetWindowLongPtrW(self.layer_window, GWL_EXSTYLE, ex);
            if !through {
                let _ = SetForegroundWindow(self.layer_window);
            }
        }
        self.draw_bar();
    }

    // ---------------------------------------------------------------- the bar

    fn label(button: Button) -> (&'static str, &'static str) {
        match button {
            Button::Tool(Tool::Pen) => ("Pen", "P"),
            Button::Tool(Tool::Marker) => ("Marker", "M"),
            Button::Tool(Tool::Arrow) => ("Arrow", "A"),
            Button::Tool(Tool::Box) => ("Box", "R"),
            Button::Tool(Tool::Laser) => ("Laser", "L"),
            Button::Zoom => ("Zoom", "Z"),
            Button::Undo => ("Undo", "Ctrl+Z"),
            Button::Clear => ("Clear", "Del"),
            Button::Through => ("Use the mouse", "Space"),
            Button::Shot => ("Screenshot", "S"),
            Button::Close => ("Close", "Esc"),
            Button::Color(_) => ("", ""),
        }
    }

    fn label_of(&self, button: Button) -> (&'static str, &'static str) {
        match button {
            Button::Through if self.through => ("Draw again", "Space"),
            other => Self::label(other),
        }
    }

    fn label_width(&self, name: &str, key: &str) -> i32 {
        if self.compact {
            return self.bar.text_width(name, &self.fonts.1) + self.px(22.0);
        }
        self.bar.text_width(name, &self.fonts.1) + self.bar.text_width(key, &self.fonts.0) + self.px(30.0)
    }

    fn buttons(&self) -> Vec<(Button, Rect)> {
        let (pad, gap, height) = (self.px(8.0), self.px(4.0), self.px(36.0));
        let mut x = pad;
        let mut out = Vec::new();
        let groups: [&[Button]; 4] = [
            &[Button::Tool(Tool::Pen), Button::Tool(Tool::Marker), Button::Tool(Tool::Arrow), Button::Tool(Tool::Box), Button::Tool(Tool::Laser)],
            &[Button::Color(0), Button::Color(1), Button::Color(2), Button::Color(3), Button::Color(4), Button::Color(5)],
            &[Button::Undo, Button::Clear, Button::Zoom, Button::Through],
            &[Button::Shot, Button::Close],
        ];
        for group in groups {
            for &button in group {
                let width = match button {
                    Button::Color(_) => self.px(28.0),
                    // As wide as its longest label, so the buttons stay where they are when it changes.
                    Button::Through => [("Use the mouse", "Space"), ("Draw again", "Space")]
                        .map(|(name, key)| self.label_width(name, key))
                        .into_iter()
                        .max()
                        .unwrap_or(0),
                    other => {
                        let (name, key) = Self::label(other);
                        self.label_width(name, key)
                    }
                };
                out.push((button, Rect::new(x, pad, width, height)));
                x += width + gap;
            }
            x += self.px(10.0);
        }
        out
    }

    fn place_bar(&mut self, screen: &Rect) -> Result<()> {
        let fits = |ink: &Self| ink.buttons().last().map_or(0, |b| b.1.right) + ink.px(8.0) <= screen.width() - ink.px(24.0);
        if !fits(self) {
            self.compact = true; // the keys are left out, and still work
        }
        let buttons = self.buttons();
        let width = buttons.last().map_or(0, |b| b.1.right) + self.px(8.0);
        let height = self.px(52.0);
        let area = Rect::new(screen.left + (screen.width() - width) / 2, screen.top + self.px(20.0), width, height);
        self.bar = Canvas::new(width, height)?;
        self.bar_area = area;
        // SAFETY: our own window.
        unsafe {
            let _ = SetWindowPos(self.bar_window, Some(HWND_TOPMOST), area.left, area.top, width, height, SWP_SHOWWINDOW | SWP_NOACTIVATE);
        }
        self.draw_bar();
        Ok(())
    }

    fn draw_bar(&mut self) {
        let c = &self.bar;
        c.fill(&c.bounds(), PANEL);
        c.frame(&c.bounds().grow(-1), 1, 0x363a43);
        for (button, cell) in self.buttons() {
            let hovered = self.hovered == Some(button);
            match button {
                Button::Color(i) => {
                    let size = self.px(20.0);
                    let dot = Rect::new(cell.left + (cell.width() - size) / 2, cell.top + (cell.height() - size) / 2, size, size);
                    if i == self.color {
                        c.disc(&dot.grow(self.px(3.0)), TEXT);
                    } else if hovered {
                        c.disc(&dot.grow(self.px(2.0)), 0x3a3f4a);
                    }
                    if COLORS[i] == 0x1c1c1e {
                        c.disc(&dot.grow(self.px(1.0)), MUTED); // black on the dark bar
                    }
                    c.disc(&dot, COLORS[i]);
                }
                other => {
                    let chosen = other == Button::Tool(self.tool)
                        || (other == Button::Through && self.through)
                        || (other == Button::Zoom && self.zoom.is_some());
                    if chosen {
                        c.fill(&cell, self.accent);
                    } else if hovered {
                        c.fill(&cell, 0x2b2f37);
                    }
                    let shade = if chosen { 0x0c0e1a } else { TEXT };
                    let (name, key) = self.label_of(other);
                    let text = Rect { left: cell.left + self.px(10.0), ..cell };
                    c.text(name, &text, &self.fonts.1, shade, DT_VCENTER | DT_SINGLELINE);
                    if !self.compact {
                        let text = Rect { right: cell.right - self.px(10.0), ..cell };
                        c.text(key, &text, &self.fonts.0, if chosen { shade } else { MUTED }, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
                    }
                }
            }
        }
        // SAFETY: our own window.
        let _ = unsafe { InvalidateRect(Some(self.bar_window), None, false) };
    }

    fn button_at(&self, p: (i32, i32)) -> Option<Button> {
        self.buttons().into_iter().find(|b| b.1.contains(p)).map(|b| b.0)
    }
}

impl Drop for Ink {
    fn drop(&mut self) {
        self.zoom = None;
        // SAFETY: our own windows.
        unsafe {
            let _ = DestroyWindow(self.bar_window);
            let _ = DestroyWindow(self.layer_window);
        }
    }
}

impl State {
    /// Starts drawing on the screen, or brings the drawing back to the front.
    pub(super) fn start_ink(&mut self, accent: u32) {
        // The shortcut again: back to drawing if the mouse was given back, otherwise the end.
        if let Some(ink) = &mut self.ink {
            if ink.through {
                ink.set_through(false);
            } else {
                self.ink = None;
            }
            return;
        }
        match Ink::start(accent) {
            Ok(ink) => self.ink = Some(ink),
            Err(e) => eprintln!("drawing on the screen failed: {}", e.message()),
        }
    }

    fn ink_button(&mut self, button: Button) {
        let Some(ink) = &mut self.ink else { return };
        match button {
            Button::Tool(tool) => {
                ink.tool = tool;
                ink.set_through(false);
            }
            Button::Color(i) => {
                ink.color = i;
                ink.set_through(false);
            }
            Button::Undo => ink.undo(),
            Button::Clear => ink.clear(),
            Button::Zoom => {
                if ink.zoom.is_some() {
                    ink.end_zoom();
                } else {
                    ink.begin_zoom();
                }
            }
            Button::Through => {
                let through = !ink.through;
                ink.set_through(through);
            }
            Button::Shot => {
                // The usual capture screen, over the screen with the drawing on it.
                ink.set_through(false);
                (self.capture)();
            }
            Button::Close => self.ink = None,
        }
    }

    fn ink_key(&mut self, key: VIRTUAL_KEY) {
        // SAFETY: plain query.
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let button = match key {
            VK_ESCAPE => Button::Close,
            VK_P => Button::Tool(Tool::Pen),
            VK_M => Button::Tool(Tool::Marker),
            VK_A => Button::Tool(Tool::Arrow),
            VK_R => Button::Tool(Tool::Box),
            VK_L => Button::Tool(Tool::Laser),
            VK_Z if !ctrl => Button::Zoom,
            VK_Z if ctrl => Button::Undo,
            VK_DELETE | VK_BACK => Button::Clear,
            VK_SPACE => Button::Through,
            VK_S => Button::Shot,
            k if (VK_1.0..=VK_6.0).contains(&k.0) => Button::Color((k.0 - VK_1.0) as usize),
            _ => return,
        };
        self.ink_button(button);
    }
}

fn point(l: LPARAM) -> (i32, i32) {
    ((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32)
}

extern "system" fn layer_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = match msg {
        WM_LBUTTONDOWN => with_state(|s| {
            if let Some(ink) = &mut s.ink {
                // SAFETY: our own window; keeps the stroke when the pointer leaves it.
                unsafe { SetCapture(window) };
                ink.press(point(l));
            }
        }),
        WM_MOUSEMOVE => with_state(|s| {
            const MK_LBUTTON: usize = 0x0001;
            const MK_SHIFT: usize = 0x0004;
            if let Some(ink) = s.ink.as_mut().filter(|_| w.0 & MK_LBUTTON != 0) {
                ink.drag(point(l), w.0 & MK_SHIFT != 0);
            }
        }),
        WM_LBUTTONUP => with_state(|s| {
            // SAFETY: releases the capture taken above.
            let _ = unsafe { ReleaseCapture() };
            if let Some(ink) = &mut s.ink {
                ink.release();
            }
        }),
        // The right button undoes, as quick as a click.
        WM_RBUTTONUP => with_state(|s| s.ink_button(Button::Undo)),
        WM_TIMER if w.0 == LASER_TIMER => with_state(|s| {
            if let Some(ink) = &mut s.ink {
                ink.tick();
            }
        }),
        WM_KEYDOWN | WM_SYSKEYDOWN => with_state(|s| {
            if l.0 & 1 << 30 == 0 {
                s.ink_key(VIRTUAL_KEY(w.0 as u16));
            }
        }),
        WM_SYSKEYUP | WM_SYSCHAR => return LRESULT(1),
        _ => None,
    };
    match handled {
        Some(()) => LRESULT(0),
        // SAFETY: default handling with the arguments we were given.
        None => unsafe { DefWindowProcW(window, msg, w, l) },
    }
}

extern "system" fn bar_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        // Clicking the bar leaves the keyboard where it is.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => drop(with_state(|s| {
            let Some(ink) = &mut s.ink else { return };
            let over = ink.button_at(point(l));
            if over != ink.hovered {
                if ink.hovered.is_none() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    };
                    // SAFETY: the structure is filled in as Windows requires.
                    let _ = unsafe { TrackMouseEvent(&mut track) };
                }
                ink.hovered = over;
                ink.draw_bar();
            }
        })),
        WM_MOUSELEAVE => drop(with_state(|s| {
            if let Some(ink) = &mut s.ink {
                ink.hovered = None;
                ink.draw_bar();
            }
        })),
        WM_LBUTTONUP => drop(with_state(|s| {
            if let Some(button) = s.ink.as_ref().and_then(|ink| ink.button_at(point(l))) {
                s.ink_button(button);
            }
        })),
        WM_PAINT => paint_window(window, |s, dc| {
            if let Some(ink) = &s.ink {
                ink.bar.copy_to(dc, &ink.bar.bounds());
            }
        }),
        // SAFETY: default handling with the arguments we were given.
        _ => return unsafe { DefWindowProcW(window, msg, w, l) },
    }
    LRESULT(0)
}

// ---------------------------------------------------------------- zoom

/// A still of one screen with the drawing on it, shown larger around the pointer. Moving the pointer looks
/// around, the wheel zooms in and out, a click or Z goes back.
struct Zoom {
    window: HWND,
    still: Canvas,
    /// The screen, in desktop coordinates.
    screen: Rect,
    level: f32,
    /// The pointer, on the screen.
    at: (i32, i32),
    /// While the pointer moves, the picture is drawn the quick way; once it rests, the smooth way.
    moving: bool,
}

/// How long the pointer rests before the smooth picture.
const RESTING_TIMER: usize = 2;

impl Zoom {
    fn start() -> Result<Self> {
        // SAFETY: a window of our own, destroyed in `Drop`; the screen's DC is released at once.
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(monitor, &mut info);
            let screen: Rect = info.rcMonitor.into();
            let still = Canvas::new(screen.width(), screen.height())?;
            let dc = GetDC(None);
            let _ = BitBlt(still.dc, 0, 0, screen.width(), screen.height(), Some(dc), screen.left, screen.top, SRCCOPY);
            ReleaseDC(None, dc);
            let class = Wide::new(ZOOM);
            let window = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class.ptr(),
                class.ptr(),
                WS_POPUP,
                screen.left,
                screen.top,
                screen.width(),
                screen.height(),
                None,
                None,
                Some(GetModuleHandleW(None)?.into()),
                None,
            )?;
            set_dwm_flag(window, DWMWA_TRANSITIONS_FORCEDISABLED, true);
            let zoom = Self { window, still, screen, level: 2.0, at: (p.x - screen.left, p.y - screen.top), moving: false };
            let _ = ShowWindow(window, SW_SHOW);
            let _ = SetForegroundWindow(window);
            Ok(zoom)
        }
    }

    /// The part of the still that fills the screen. What is under the pointer stays under it, so moving to an
    /// edge of the screen shows that edge.
    fn source(&self) -> Rect {
        let (w, h) = (self.screen.width() as f32, self.screen.height() as f32);
        let keep = 1.0 - 1.0 / self.level;
        let (left, top) = (self.at.0 as f32 * keep, self.at.1 as f32 * keep);
        Rect::new(left.round() as i32, top.round() as i32, (w / self.level).round() as i32, (h / self.level).round() as i32)
    }

    fn paint(&self, dc: HDC) {
        let s = self.source();
        // SAFETY: both DCs are alive for the call.
        unsafe {
            SetStretchBltMode(dc, if self.moving { COLORONCOLOR } else { HALFTONE });
            let _ = SetBrushOrgEx(dc, 0, 0, None);
            let _ = StretchBlt(dc, 0, 0, self.screen.width(), self.screen.height(), Some(self.still.dc), s.left, s.top, s.width(), s.height(), SRCCOPY);
        }
    }

    fn look_at(&mut self, at: (i32, i32)) {
        if at != self.at {
            self.at = at;
            self.changed();
        }
    }

    /// `steps` of the wheel: up zooms in.
    fn wheel(&mut self, steps: f32) {
        self.level = (self.level * 1.25f32.powf(steps)).clamp(1.25, 8.0);
        self.changed();
    }

    fn changed(&mut self) {
        self.moving = true;
        // SAFETY: our own window; setting the timer again starts it over.
        unsafe {
            SetTimer(Some(self.window), RESTING_TIMER, 150, None);
            let _ = InvalidateRect(Some(self.window), None, false);
        }
    }

    fn rested(&mut self) {
        self.moving = false;
        // SAFETY: our own window and timer.
        unsafe {
            let _ = KillTimer(Some(self.window), RESTING_TIMER);
            let _ = InvalidateRect(Some(self.window), None, false);
        }
    }
}

impl Drop for Zoom {
    fn drop(&mut self) {
        // SAFETY: our own window.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

impl Ink {
    fn begin_zoom(&mut self) {
        match Zoom::start() {
            Ok(zoom) => self.zoom = Some(zoom),
            Err(e) => eprintln!("zoom failed: {}", e.message()),
        }
        // SAFETY: our own window; the bar stays over the zoom.
        unsafe {
            let _ = SetWindowPos(self.bar_window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        self.draw_bar();
    }

    fn end_zoom(&mut self) {
        self.zoom = None;
        if !self.through {
            // SAFETY: our own window takes the keyboard back.
            let _ = unsafe { SetForegroundWindow(self.layer_window) };
        }
        self.draw_bar();
    }
}

extern "system" fn zoom_proc(window: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => drop(with_state(|s| {
            if let Some(zoom) = s.ink.as_mut().and_then(|i| i.zoom.as_mut()) {
                zoom.look_at(point(l));
            }
        })),
        WM_MOUSEWHEEL => drop(with_state(|s| {
            if let Some(zoom) = s.ink.as_mut().and_then(|i| i.zoom.as_mut()) {
                zoom.wheel((w.0 >> 16) as u16 as i16 as f32 / WHEEL_DELTA as f32);
            }
        })),
        WM_TIMER if w.0 == RESTING_TIMER => drop(with_state(|s| {
            if let Some(zoom) = s.ink.as_mut().and_then(|i| i.zoom.as_mut()) {
                zoom.rested();
            }
        })),
        WM_LBUTTONUP | WM_RBUTTONUP => drop(with_state(|s| s.ink_button(Button::Zoom))),
        WM_KEYDOWN | WM_SYSKEYDOWN => drop(with_state(|s| {
            let key = VIRTUAL_KEY(w.0 as u16);
            if l.0 & 1 << 30 != 0 {
                return;
            }
            // Esc leaves the zoom, not the drawing.
            if key == VK_ESCAPE { s.ink_button(Button::Zoom) } else { s.ink_key(key) }
        })),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => paint_window(window, |s, dc| {
            if let Some(zoom) = s.ink.as_ref().and_then(|i| i.zoom.as_ref()) {
                zoom.paint(dc);
            }
        }),
        // SAFETY: default handling with the arguments we were given.
        _ => return unsafe { DefWindowProcW(window, msg, w, l) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer() -> Vec<u32> {
        vec![BACKGROUND; 100 * 60]
    }
    fn at(p: &[u32], x: usize, y: usize) -> u32 {
        p[y * 100 + x]
    }
    fn alpha(v: u32) -> u32 {
        v >> 24
    }

    #[test]
    fn a_pen_line_covers_what_it_passes() {
        let mut p = layer();
        paint(&mut p, 100, 60, &Stroke { tool: Tool::Pen, color: 0xff0000, width: 4.0, points: vec![(10.0, 30.0), (90.0, 30.0)] });
        assert_eq!(at(&p, 50, 30), 0xffff0000, "solid red on the line");
        assert_eq!(at(&p, 50, 40), BACKGROUND, "nothing beside it");
        assert!(alpha(at(&p, 50, 32)) > 0 && alpha(at(&p, 50, 32)) < 255, "soft edges");
    }

    #[test]
    fn a_marker_is_see_through_and_does_not_darken_itself() {
        let mut p = layer();
        let s = Stroke { tool: Tool::Marker, color: 0xffcc00, width: 10.0, points: vec![(10.0, 30.0), (90.0, 30.0), (10.0, 31.0), (90.0, 30.0)] };
        paint(&mut p, 100, 60, &s);
        let a = alpha(at(&p, 50, 30));
        assert!((90..=110).contains(&a), "about 38%: {a}");
        let once = at(&p, 50, 30);
        let mut q = layer();
        paint(&mut q, 100, 60, &Stroke { points: vec![(10.0, 30.0), (90.0, 30.0)], ..s });
        assert_eq!(at(&q, 50, 30), once, "passing twice is the same as once");
    }

    #[test]
    fn arrows_have_a_head_and_boxes_four_sides() {
        let arrow = Stroke { tool: Tool::Arrow, color: 0x0a84ff, width: 4.0, points: vec![(10.0, 30.0), (60.0, 30.0), (90.0, 30.0)] };
        assert_eq!(arrow.segments().len(), 3, "shaft and two wings, from the first point to the last");
        let mut p = layer();
        paint(&mut p, 100, 60, &arrow);
        assert!(alpha(at(&p, 82, 25)) > 0 && alpha(at(&p, 82, 35)) > 0, "a wing on each side near the tip");
        let mut q = layer();
        paint(&mut q, 100, 60, &Stroke { tool: Tool::Box, color: 0x34c759, width: 2.0, points: vec![(20.0, 10.0), (80.0, 50.0)] });
        for (x, y) in [(50, 10), (80, 30), (50, 50), (20, 30)] {
            assert_eq!(alpha(at(&q, x, y)), 255, "side through {x},{y}");
        }
        assert_eq!(at(&q, 50, 30), BACKGROUND, "empty inside");
    }

    #[test]
    fn laser_lines_stay_a_moment_then_fade_away() {
        assert_eq!(laser_left(Duration::ZERO), 1.0);
        assert_eq!(laser_left(LASER_HOLD), 1.0);
        let half = laser_left(LASER_HOLD + LASER_FADE / 2);
        assert!((0.45..=0.55).contains(&half), "{half}");
        assert_eq!(laser_left(LASER_HOLD + LASER_FADE), 0.0);
        assert_eq!(laser_left(Duration::from_secs(60)), 0.0);
        // A faded line leaves nothing behind, and a half faded one is lighter.
        let s = Stroke { tool: Tool::Laser, color: 0xff3b30, width: 6.0, points: vec![(10.0, 30.0), (90.0, 30.0)] };
        let full = Rect::new(0, 0, 100, 60);
        let mut p = layer();
        paint_in(&mut p, 100, 60, &s, &full, 0.0);
        assert!(p.iter().all(|&v| v == BACKGROUND));
        paint_in(&mut p, 100, 60, &s, &full, 0.5);
        assert!((120..=135).contains(&alpha(at(&p, 50, 30))));
        // Only inside the part that is drawn anew.
        let mut q = layer();
        paint_in(&mut q, 100, 60, &s, &Rect::new(0, 0, 50, 60), 1.0);
        assert_eq!((alpha(at(&q, 40, 30)), at(&q, 60, 30)), (255, BACKGROUND));
    }

    #[test]
    fn strokes_outside_the_screen_are_cut_off() {
        let mut p = layer();
        paint(&mut p, 100, 60, &Stroke { tool: Tool::Pen, color: 0xffffff, width: 6.0, points: vec![(-50.0, -50.0), (150.0, 120.0)] });
        paint(&mut p, 100, 60, &Stroke { tool: Tool::Pen, color: 0xffffff, width: 6.0, points: vec![(500.0, 500.0)] });
        assert_eq!(p.len(), 6000);
    }
    /// While a line is drawn only its newest piece is added; the result must be the same as drawing it whole.
    #[test]
    fn drawing_piece_by_piece_is_the_same_as_all_at_once() {
        let full = Rect::new(0, 0, 100, 60);
        let mut base = layer();
        paint(&mut base, 100, 60, &Stroke { tool: Tool::Pen, color: 0x0a84ff, width: 6.0, points: vec![(0.0, 25.0), (100.0, 35.0)] });
        for tool in [Tool::Pen, Tool::Marker] {
            let points = vec![(5.0, 5.0), (30.0, 40.0), (31.0, 41.0), (60.0, 20.0), (95.0, 55.0), (20.0, 30.0)];
            let stroke = Stroke { tool, color: 0xff3b30, width: 9.0, points: points.clone() };
            let (mut live, mut cover) = (base.clone(), Cover::new(full));
            for w in points.windows(2) {
                let part = cover.add((w[0], w[1]), stroke.width / 2.0);
                cover.show(&mut live, Some(&base), 100, &part, stroke.color, stroke.opacity());
            }
            let mut whole = base.clone();
            paint(&mut whole, 100, 60, &stroke);
            assert!(live == whole, "{tool:?}");
        }
        // An arrow is drawn anew each time the pointer moves: nothing of where it was before may stay.
        let (mut live, mut cover) = (base.clone(), Cover::new(full));
        let mut changed = Vec::new();
        for tip in [(90.0, 10.0), (50.0, 50.0), (80.0, 40.0)] {
            let arrow = Stroke { tool: Tool::Arrow, color: 0xffcc00, width: 4.0, points: vec![(10.0, 10.0), tip] };
            for part in changed.drain(..) {
                cover.clear(&part);
                cover.show(&mut live, Some(&base), 100, &part, arrow.color, 1.0);
            }
            for segment in arrow.segments() {
                let part = cover.add(segment, arrow.width / 2.0);
                cover.show(&mut live, Some(&base), 100, &part, arrow.color, 1.0);
                changed.push(part);
            }
        }
        let mut whole = base.clone();
        paint(&mut whole, 100, 60, &Stroke { tool: Tool::Arrow, color: 0xffcc00, width: 4.0, points: vec![(10.0, 10.0), (80.0, 40.0)] });
        assert!(live == whole, "arrow");
    }
}
