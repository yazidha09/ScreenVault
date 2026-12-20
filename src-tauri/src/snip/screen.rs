//! A continuous view of one part of the desktop.
//!
//! Pictures come from the graphics card (desktop duplication), which costs next to nothing and works
//! for games. Where that is impossible, for example across two monitors, they are copied with GDI.

use super::gdi::Canvas;
use super::geometry::Rect;
use std::time::{Duration, Instant};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Screen {
    area: Rect,
    /// Latest picture, as `0x00RRGGBB`.
    pixels: Vec<u32>,
    next: Vec<u32>,
    source: Option<Duplication>,
    /// When the fast source failed, to try it again after a while.
    lost_at: Option<Instant>,
    copy: Canvas,
}

impl Screen {
    /// Takes the first picture.
    pub fn open(area: Rect) -> Result<Self> {
        let size = (area.width() * area.height()) as usize;
        let copy = Canvas::new(area.width(), area.height())?;
        let mut screen = Self { area, pixels: vec![0; size], next: vec![0; size], source: None, lost_at: None, copy };
        screen.copy_with_gdi()?;
        std::mem::swap(&mut screen.pixels, &mut screen.next);
        screen.source = Duplication::open(&area).inspect_err(|e| eprintln!("slow screen source: {}", e.message())).ok();
        Ok(screen)
    }

    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    /// Brings `pixels` up to date. True if anything has changed.
    pub fn update(&mut self) -> Result<bool> {
        if self.source.is_none() && self.lost_at.is_some_and(|t| t.elapsed() > Duration::from_millis(500)) {
            // Changing the resolution, the lock screen and games taking over interrupt it.
            self.source = Duplication::open(&self.area).ok();
            self.lost_at = self.source.is_none().then(Instant::now);
        }
        match self.source.as_mut().map(|s| s.read(&mut self.next)) {
            Some(Ok(false)) => return Ok(false),
            Some(Ok(true)) => {}
            Some(Err(_)) => {
                self.source = None;
                self.lost_at = Some(Instant::now());
                self.copy_with_gdi()?;
            }
            None => self.copy_with_gdi()?,
        }
        // Something has moved on that monitor, but not necessarily in this part of it.
        if self.next == self.pixels {
            return Ok(false);
        }
        std::mem::swap(&mut self.pixels, &mut self.next);
        Ok(true)
    }

    fn copy_with_gdi(&mut self) -> Result<()> {
        let a = self.area;
        // SAFETY: the screen's device context is released right after use.
        unsafe {
            let screen = GetDC(None);
            let copied = BitBlt(self.copy.dc, 0, 0, a.width(), a.height(), Some(screen), a.left, a.top, SRCCOPY);
            ReleaseDC(None, screen);
            copied?;
        }
        for (to, from) in self.next.iter_mut().zip(self.copy.pixels()) {
            *to = from & 0xff_ffff;
        }
        Ok(())
    }
}

struct Duplication {
    context: ID3D11DeviceContext,
    output: IDXGIOutputDuplication,
    /// Memory the processor can read, with the size of the area.
    staging: ID3D11Texture2D,
    region: D3D11_BOX,
}

impl Drop for Duplication {
    fn drop(&mut self) {
        // SAFETY: our own context. Drivers otherwise hold on to what it used for an unspecified time.
        unsafe {
            self.context.ClearState();
            self.context.Flush();
        }
    }
}

fn unsupported() -> windows::core::Error {
    DXGI_ERROR_UNSUPPORTED.into()
}

impl Duplication {
    fn open(area: &Rect) -> Result<Self> {
        // SAFETY: COM calls on objects obtained here; descriptions are fully initialised.
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut adapters = 0;
            while let Ok(adapter) = factory.EnumAdapters1(adapters) {
                adapters += 1;
                let mut outputs = 0;
                while let Ok(output) = adapter.EnumOutputs(outputs) {
                    outputs += 1;
                    let description = output.GetDesc()?;
                    let monitor = Rect::from(description.DesktopCoordinates);
                    if area.intersect(&monitor) == *area {
                        let upright = [DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED];
                        if !upright.contains(&description.Rotation) {
                            return Err(unsupported()); // pictures would arrive turned around
                        }
                        return Self::start(&adapter, &output, area.offset(-monitor.left, -monitor.top));
                    }
                }
            }
            Err(unsupported())
        }
    }

    /// `part` is relative to the monitor.
    unsafe fn start(adapter: &IDXGIAdapter1, output: &IDXGIOutput, part: Rect) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let (device, context) = (device.ok_or_else(unsupported)?, context.ok_or_else(unsupported)?);
        let duplication = output.cast::<IDXGIOutput1>()?.DuplicateOutput(&device)?;
        if duplication.GetDesc().ModeDesc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(unsupported());
        }
        let size = D3D11_TEXTURE2D_DESC {
            Width: part.width() as u32,
            Height: part.height() as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging = None;
        device.CreateTexture2D(&size, None, Some(&mut staging))?;
        let region = D3D11_BOX {
            left: part.left as u32,
            top: part.top as u32,
            front: 0,
            right: part.right as u32,
            bottom: part.bottom as u32,
            back: 1,
        };
        Ok(Self { context, output: duplication, staging: staging.ok_or_else(unsupported)?, region })
    }

    /// Copies the area into `out` if the monitor shows something new.
    fn read(&mut self, out: &mut [u32]) -> Result<bool> {
        // SAFETY: every acquired frame is released before returning, and the mapped memory is read
        // within its row pitch while it is mapped.
        unsafe {
            let (mut info, mut frame) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            match self.output.AcquireNextFrame(0, &mut info, &mut frame) {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
                other => other?,
            }
            let copied = (|| -> Result<bool> {
                // Without a time, only the mouse pointer has moved.
                let Some(frame) = frame.filter(|_| info.LastPresentTime != 0) else { return Ok(false) };
                let texture: ID3D11Texture2D = frame.cast()?;
                self.context.CopySubresourceRegion(&self.staging, 0, 0, 0, 0, &texture, 0, Some(&self.region));
                Ok(true)
            })();
            let released = self.output.ReleaseFrame();
            if !copied? {
                return Ok(false);
            }
            released?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let width = (self.region.right - self.region.left) as usize;
            for (y, row) in out.chunks_exact_mut(width).enumerate() {
                let source = mapped.pData.cast::<u8>().add(y * mapped.RowPitch as usize).cast::<u32>();
                for (to, from) in row.iter_mut().zip(std::slice::from_raw_parts(source, width)) {
                    *to = from & 0xff_ffff;
                }
            }
            self.context.Unmap(&self.staging, 0);
            Ok(true)
        }
    }
}

/// The mouse pointer, which pictures of the screen do not contain.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Pointer {
    shape: isize,
    /// Desktop coordinates of its top left corner.
    at: (i32, i32),
}

impl Pointer {
    /// The pointer right now; a default one if it is hidden.
    pub fn now() -> Self {
        let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        // SAFETY: plain queries; the bitmaps that GetIconInfo creates are deleted again.
        unsafe {
            if GetCursorInfo(&mut info).is_err() || info.flags != CURSOR_SHOWING || info.hCursor.is_invalid() {
                return Self::default();
            }
            let mut icon = ICONINFO::default();
            if GetIconInfo(info.hCursor.into(), &mut icon).is_err() {
                return Self::default();
            }
            let _ = DeleteObject(icon.hbmMask.into());
            let _ = DeleteObject(icon.hbmColor.into());
            let at = (info.ptScreenPos.x - icon.xHotspot as i32, info.ptScreenPos.y - icon.yHotspot as i32);
            Self { shape: info.hCursor.0 as isize, at }
        }
    }

    pub fn draw(&self, canvas: &Canvas, area: &Rect) {
        if self.shape != 0 {
            let (x, y) = (self.at.0 - area.left, self.at.1 - area.top);
            // SAFETY: a pointer that has been destroyed meanwhile is simply not drawn.
            let _ = unsafe { DrawIconEx(canvas.dc, x, y, HICON(self.shape as *mut _), 0, 0, 0, None, DI_NORMAL) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both sources must agree on what is on the screen. Needs a desktop that is not busy.
    #[test]
    #[ignore]
    fn the_fast_source_shows_the_same_as_the_slow_one() {
        let area = Rect::new(0, 0, 301, 203);
        let mut screen = Screen::open(area).unwrap();
        assert!(screen.source.is_some());
        for _ in 0..20 {
            screen.update().unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        let fast = screen.pixels().to_vec();
        screen.copy_with_gdi().unwrap();
        let same = fast.iter().zip(&screen.next).filter(|(a, b)| a == b).count();
        assert!(same * 100 > fast.len() * 98, "{same} of {}", fast.len());
    }
}
