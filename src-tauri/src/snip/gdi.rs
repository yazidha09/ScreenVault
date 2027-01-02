//! Small safe layer over the GDI calls the overlay needs.

use super::geometry::Rect;
use screenvault_core::i18n::tr;
use std::ffi::c_void;
use windows::core::{Result, PCWSTR};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::*;

impl From<Rect> for RECT {
    fn from(r: Rect) -> Self {
        RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }
}
impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
    }
}

/// `0xRRGGBB` as GDI wants it.
pub fn color(rgb: u32) -> COLORREF {
    COLORREF((rgb & 0xff) << 16 | rgb & 0xff00 | rgb >> 16 & 0xff)
}

/// An image in memory that GDI can draw on and whose pixels (`0x00RRGGBB`) can be read directly.
pub struct Canvas {
    pub dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u32,
    pub width: i32,
    pub height: i32,
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top row first
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: `info` is valid for the call; the bitmap and its memory live until drop.
        unsafe {
            let mut pixels: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut pixels, None, 0)?;
            let dc = CreateCompatibleDC(None);
            let previous = SelectObject(dc, bitmap.into());
            SetBkMode(dc, TRANSPARENT);
            SetStretchBltMode(dc, COLORONCOLOR);
            Ok(Self { dc, bitmap, previous, pixels: pixels.cast(), width, height })
        }
    }

    pub fn pixels(&self) -> &[u32] {
        // SAFETY: the section holds exactly width * height pixels; the flush finishes pending drawing.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts(self.pixels, (self.width * self.height) as usize)
        }
    }

    pub fn pixels_mut(&mut self) -> &mut [u32] {
        // SAFETY: as above, and `&mut self` makes the access exclusive.
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.pixels, (self.width * self.height) as usize)
        }
    }

    pub fn pixel(&self, (x, y): (i32, i32)) -> u32 {
        let inside = x >= 0 && y >= 0 && x < self.width && y < self.height;
        if inside { self.pixels()[(y * self.width + x) as usize] & 0xff_ffff } else { 0 }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    /// Copies `area` to the same place on another device.
    pub fn copy_to(&self, target: HDC, area: &Rect) {
        let a = area.intersect(&self.bounds());
        if !a.is_empty() {
            // SAFETY: both device contexts are alive.
            let _ = unsafe { BitBlt(target, a.left, a.top, a.width(), a.height(), Some(self.dc), a.left, a.top, SRCCOPY) };
        }
    }

    /// Draws all of this, made smaller or larger, over all of `target`.
    pub fn shrink_to(&self, target: &Canvas) {
        // SAFETY: both canvases are alive.
        unsafe {
            SetStretchBltMode(target.dc, HALFTONE);
            let (w, h) = (target.width, target.height);
            let _ = StretchBlt(target.dc, 0, 0, w, h, Some(self.dc), 0, 0, self.width, self.height, SRCCOPY);
        }
    }

    /// Draws all of this over `target`, as large as fits without changing its shape, in the middle.
    /// The rest of `target` is black.
    pub fn fit_to(&self, target: &Canvas) {
        // One column or row more, as with a window of odd size in a video: left out, rather than
        // squeezed in, which would blur everything.
        if (0..=1).contains(&(self.width - target.width)) && (0..=1).contains(&(self.height - target.height)) {
            // SAFETY: both canvases are alive.
            let _ = unsafe { BitBlt(target.dc, 0, 0, target.width, target.height, Some(self.dc), 0, 0, SRCCOPY) };
            return;
        }
        let (w, h) = (self.width.max(1) as f32, self.height.max(1) as f32);
        let scale = (target.width as f32 / w).min(target.height as f32 / h);
        // Within a pixel of the whole target, it is the whole target: no thin black line.
        let near = |v: f32, whole: i32| if (v.round() as i32 - whole).abs() <= 1 { whole } else { (v.round() as i32).clamp(1, whole) };
        let (dw, dh) = (near(w * scale, target.width), near(h * scale, target.height));
        let (x, y) = ((target.width - dw) / 2, (target.height - dh) / 2);
        if (dw, dh) != (target.width, target.height) {
            target.fill(&target.bounds(), 0);
        }
        // SAFETY: both canvases are alive.
        unsafe {
            if (dw, dh) == (self.width, self.height) {
                let _ = BitBlt(target.dc, x, y, dw, dh, Some(self.dc), 0, 0, SRCCOPY);
            } else {
                SetStretchBltMode(target.dc, HALFTONE);
                let _ = StretchBlt(target.dc, x, y, dw, dh, Some(self.dc), 0, 0, self.width, self.height, SRCCOPY);
            }
        }
    }

    pub fn fill(&self, area: &Rect, rgb: u32) {
        if area.is_empty() {
            return;
        }
        // SAFETY: the stock DC brush needs no cleanup.
        unsafe {
            SetDCBrushColor(self.dc, color(rgb));
            FillRect(self.dc, &(*area).into(), HBRUSH(GetStockObject(DC_BRUSH).0));
        }
    }

    /// A filled circle inside `area`.
    pub fn disc(&self, area: &Rect, rgb: u32) {
        // SAFETY: stock objects need no cleanup; the device context is ours.
        unsafe {
            let brush = SelectObject(self.dc, GetStockObject(DC_BRUSH));
            let pen = SelectObject(self.dc, GetStockObject(DC_PEN));
            SetDCBrushColor(self.dc, color(rgb));
            SetDCPenColor(self.dc, color(rgb));
            let _ = Ellipse(self.dc, area.left, area.top, area.right, area.bottom);
            SelectObject(self.dc, brush);
            SelectObject(self.dc, pen);
        }
    }

    /// A straight line from `a` to `b`, both included.
    pub fn line(&self, a: (i32, i32), b: (i32, i32), thickness: i32, rgb: u32) {
        // SAFETY: the pen is selected, used, put back and deleted within this call.
        unsafe {
            let pen = CreatePen(PS_SOLID, thickness, color(rgb));
            let old = SelectObject(self.dc, pen.into());
            let _ = MoveToEx(self.dc, a.0, a.1, None);
            let _ = LineTo(self.dc, b.0, b.1);
            let _ = LineTo(self.dc, b.0 + 1, b.1); // LineTo leaves out the last pixel
            SelectObject(self.dc, old);
            let _ = DeleteObject(pen.into());
        }
    }

    /// A border of `thickness` just outside `area`.
    pub fn frame(&self, area: &Rect, thickness: i32, rgb: u32) {
        let o = area.grow(thickness);
        self.fill(&Rect { bottom: area.top, ..o }, rgb);
        self.fill(&Rect { top: area.bottom, ..o }, rgb);
        self.fill(&Rect { right: area.left, top: area.top, bottom: area.bottom, left: o.left }, rgb);
        self.fill(&Rect { left: area.right, top: area.top, bottom: area.bottom, right: o.right }, rgb);
    }

    /// Draws `text` in the language of the interface, as all text drawn here is ScreenVault's own.
    pub fn text(&self, text: &str, area: &Rect, font: &Font, rgb: u32, format: DRAW_TEXT_FORMAT) {
        // Windows reads from the pointer even when told there is nothing: an empty slice has no memory behind it.
        if text.is_empty() {
            return;
        }
        let mut chars: Vec<u16> = tr(text).encode_utf16().collect();
        // SAFETY: the font outlives the call and is deselected before returning.
        unsafe {
            let before = SelectObject(self.dc, font.0.into());
            SetTextColor(self.dc, color(rgb));
            DrawTextW(self.dc, &mut chars, &mut (*area).into(), format | DT_NOPREFIX);
            SelectObject(self.dc, before);
        }
    }

    pub fn text_width(&self, text: &str, font: &Font) -> i32 {
        if text.is_empty() {
            return 0;
        }
        let mut chars: Vec<u16> = tr(text).encode_utf16().collect();
        let mut r = RECT::default();
        // SAFETY: as in `text`; DT_CALCRECT only measures.
        unsafe {
            let before = SelectObject(self.dc, font.0.into());
            DrawTextW(self.dc, &mut chars, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
            SelectObject(self.dc, before);
        }
        r.right - r.left
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: created together in `new` and not used afterwards.
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub struct Font(HFONT);

impl Font {
    pub fn new(height: i32, bold: bool) -> Self {
        let mut f = LOGFONTW {
            lfHeight: -height,
            lfWeight: if bold { 600 } else { 400 },
            lfQuality: CLEARTYPE_QUALITY,
            ..Default::default()
        };
        for (to, from) in f.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
            *to = from;
        }
        // SAFETY: `f` is fully initialised.
        Self(unsafe { CreateFontIndirectW(&f) })
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: never left selected, see `text`.
        let _ = unsafe { DeleteObject(self.0.into()) };
    }
}

/// Null-terminated UTF-16 for window titles and class names.
pub struct Wide(Vec<u16>);
impl Wide {
    pub fn new(s: &str) -> Self {
        Self(s.encode_utf16().chain([0]).collect())
    }
    pub fn ptr(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }
}
